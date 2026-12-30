use super::super::detection::{
    AttachmentKey, DeviceSupport, PresenceSource, SimulatedGuitar, SimulatedJob, SimulatedNotice,
    SimulatedOutcome,
};
use super::super::tabs::{Connection, DeviceTab};
use super::*;
use std::cell::RefCell;
use std::rc::Rc;
use variax_workbench::device_probe::{
    MetadataError, OsMetadataSource, PODXT_LIVE_USB, SoundCard, SyntheticSysfs, UsbDevice,
    UsbInterface,
};
use variax_workbench::pod_hd500x::{USB_PRODUCT_ID, USB_VENDOR_ID};

#[derive(Default)]
struct FakeSnapshot {
    usb: Vec<UsbDevice>,
    results: std::collections::BTreeMap<AttachmentKey, SimulatedOutcome>,
    completed: Vec<SimulatedJob>,
    notices: std::collections::BTreeMap<AttachmentKey, Vec<SimulatedNotice>>,
    fail: bool,
    reads: usize,
    address: Option<u8>,
    addresses: std::collections::BTreeMap<String, u8>,
    registry_id: Option<u64>,
    #[cfg(feature = "usb")]
    winusb_candidate: Option<bool>,
    interfaces_unavailable: bool,
    readiness_reason: Option<String>,
}

#[derive(Clone, Default)]
struct FakePresence(Rc<RefCell<FakeSnapshot>>);

impl OsMetadataSource for FakePresence {
    fn usb_devices(&self) -> Result<Vec<UsbDevice>, MetadataError> {
        let mut snapshot = self.0.borrow_mut();
        snapshot.reads += 1;
        if snapshot.fail {
            Err(MetadataError::Unreadable("injected USB metadata".into()))
        } else {
            Ok(snapshot.usb.clone())
        }
    }

    fn sound_cards(&self) -> Result<Vec<SoundCard>, MetadataError> {
        panic!("presence checks should only use cached USB data")
    }
}

impl PresenceSource for FakePresence {
    fn attachment_routes(
        &self,
        device: &variax_workbench::device_probe::UsbDevice,
    ) -> variax_workbench::attachment_key::AttachmentRoutes {
        let snapshot = self.0.borrow();
        #[cfg(feature = "usb")]
        if let Some(candidate) = snapshot.winusb_candidate {
            return crate::editor::detection::windows_attachment_routes(device, candidate);
        }
        crate::editor::detection::fixture_routes(snapshot.registry_id, device)
    }

    fn metadata(&self) -> &dyn OsMetadataSource {
        self
    }

    fn usb_address(&self, path: &str) -> Option<u8> {
        let snapshot = self.0.borrow();
        snapshot
            .addresses
            .get(path)
            .copied()
            .or(snapshot.address)
            .or(Some(10))
    }

    fn usb_registry_id(&self, _: &str) -> Option<u64> {
        self.0.borrow().registry_id
    }

    fn usb_open_candidate(&self, _: &str) -> bool {
        !self.0.borrow().interfaces_unavailable
    }

    fn usb_readiness_reason(&self, _: &str) -> Option<String> {
        self.0.borrow().readiness_reason.clone()
    }

    fn simulated_identity(&self, job: &SimulatedJob) -> Option<SimulatedOutcome> {
        let mut snapshot = self.0.borrow_mut();
        let outcome = snapshot.results.remove(&job.attachment)?;
        snapshot.completed.push(job.clone());
        Some(outcome)
    }
    fn simulated_notices(&self, attachment: &AttachmentKey) -> Vec<SimulatedNotice> {
        self.0
            .borrow_mut()
            .notices
            .remove(attachment)
            .unwrap_or_default()
    }
}

impl FakePresence {
    fn notice(&self, parent: &AttachmentKey, notice: SimulatedNotice) {
        self.0
            .borrow_mut()
            .notices
            .entry(parent.clone())
            .or_default()
            .push(notice);
    }

    fn usb(&self, pod: bool, hd: bool) {
        self.usb_paths(if pod { &["8-2.1"] } else { &[] }, hd);
    }

    fn usb_paths(&self, paths: &[&str], hd: bool) {
        let mut usb = SyntheticSysfs::new();
        for path in paths {
            usb.add_device(
                path,
                PODXT_LIVE_USB.0,
                PODXT_LIVE_USB.1,
                "PODxt Live",
                &[(0, Some("snd_usb_pod"))],
            );
        }
        if hd {
            usb.add_device("8-3", USB_VENDOR_ID, USB_PRODUCT_ID, "HD500X", &[]);
        }
        self.0.borrow_mut().usb = usb.usb_devices().unwrap();
    }

    fn guitar(&self, parent: AttachmentKey) {
        self.finish(parent, SimulatedGuitar::Verified("3.10"));
    }

    fn finish(&self, parent: AttachmentKey, guitar: SimulatedGuitar) {
        self.0.borrow_mut().results.insert(
            parent,
            SimulatedOutcome::Finished {
                pod_firmware: Some("3.01"),
                guitar,
            },
        );
    }
}

fn fixture() -> (egui::Context, Workbench, FakePresence) {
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
    app.theme_polled = Instant::now();
    let source = FakePresence::default();
    app.detection = Some(DetectionService::new(Box::new(source.clone())));
    (ctx, app, source)
}

#[cfg(feature = "usb")]
#[test]
fn physical_usb_event_burst_retires_and_reidentifies_between_polls() {
    use super::super::detection::SimulatedJobKind;
    use line6_devices::transport::physical_usb::{Attachment, Change, Monitor, PhysicalUsbEvent};

    for attachment in [
        Attachment::LinuxDevice {
            path: "8-2.1".into(),
            address: Some(10),
        },
        Attachment::MacRegistryId(30),
        Attachment::WindowsInstance(r"usb\vid_0e41&pid_4650\podxt".into()),
    ] {
        let (ctx, mut app, source) = fixture();
        source.usb(true, false);
        let path = match &attachment {
            Attachment::MacRegistryId(id) => {
                source.0.borrow_mut().registry_id = Some(*id);
                "8-2.1"
            }
            Attachment::WindowsInstance(_) => {
                let path = r"USB\VID_0E41&PID_4650\Podxt";
                source.0.borrow_mut().usb[0].sysfs_name = path.into();
                path
            }
            Attachment::LinuxDevice { path, .. } => path,
        };
        tick(&ctx, &mut app);
        let old = app.detection.as_ref().unwrap().attachment_key(path);
        source.guitar(old.clone());
        tick(&ctx, &mut app);
        let (_, tab, device) = entries(&app)[0];
        assert!(device.verified_attachment().is_some());
        let scans = source.0.borrow().reads;
        let identity_jobs = source.0.borrow().completed.len();

        // Queue the two events from a 20 ms replug before any inventory poll.
        // The fixture still lists the same topology and address in its snapshots.
        let events = [Change::Removed, Change::Added].map(|change| {
            Ok(PhysicalUsbEvent {
                change,
                attachment: attachment.clone(),
            })
        });
        app.physical_usb = Some(Monitor::fixture(events));
        app.poll_detection(&ctx);

        let returned = app.detection.as_ref().unwrap().attachment_key(path);
        assert_eq!(source.0.borrow().reads, scans + 1);
        assert_eq!(returned.path, old.path);
        assert_eq!(returned.address, old.address);
        assert_eq!(returned.registry_id, old.registry_id);
        assert_ne!(returned.generation, old.generation);
        assert!(entries(&app)[0].2.verified_attachment().is_none());

        source.guitar(returned.clone());
        if old.registry_id.is_some() {
            app.detection.as_mut().unwrap().make_mac_identity_due();
        }
        tick(&ctx, &mut app);
        let (_, returned_tab, device) = entries(&app)[0];
        assert_eq!(returned_tab, tab);
        assert_eq!(device.device.key.attachment, returned);
        assert!(device.verified_attachment().is_some());
        let snapshot = source.0.borrow();
        assert!(
            snapshot.completed[identity_jobs..]
                .iter()
                .any(|job| { job.kind == SimulatedJobKind::Initial && job.attachment == returned })
        );
    }
}

#[cfg(feature = "usb")]
#[test]
fn physical_usb_stream_loss_after_remove_recovers_through_passive_inventory() {
    use line6_devices::transport::physical_usb::{Attachment, Change, Monitor, PhysicalUsbEvent};

    let (ctx, mut app, source) = fixture();
    source.usb(true, false);
    tick(&ctx, &mut app);
    let old = app.detection.as_ref().unwrap().attachment_key("8-2.1");
    source.guitar(old.clone());
    tick(&ctx, &mut app);
    let removed = PhysicalUsbEvent {
        change: Change::Removed,
        attachment: Attachment::LinuxDevice {
            path: old.path.clone(),
            address: old.address,
        },
    };
    app.physical_usb = Some(Monitor::fixture([Ok(removed)]));
    app.next_detection = Instant::now() + Duration::from_secs(5);
    app.poll_detection(&ctx);
    assert_ne!(entries(&app)[0].2.connection, Connection::Present);
    app.physical_usb = Some(Monitor::fixture([Err(
        std::io::ErrorKind::BrokenPipe.into()
    )]));
    app.poll_detection(&ctx);
    assert!(app.physical_usb.is_none());
    let returned = app.detection.as_ref().unwrap().attachment_key("8-2.1");
    assert_ne!(returned.generation, old.generation);
}

#[test]
fn passive_unknown_and_ambiguous_rows_follow_hotplug() {
    let (ctx, mut app, source) = fixture();
    let mut usb = SyntheticSysfs::new();
    usb.add_device("8-5", 0x0e41, 0x4152, "fixture", &[]);
    usb.add_device("8-6", 0x0e41, 0xffff, "fixture", &[]);
    usb.add_device("8-7", 0x1234, 0xffff, "other", &[]);
    usb.add_device("8-8", 0x0e41, 0x414a, "fixture", &[]);
    usb.add_device("8-9", 0x0e41, 0x414b, "fixture", &[]);
    source.0.borrow_mut().usb = usb.usb_devices().unwrap();
    app.poll_detection(&ctx);
    let rows: Vec<_> = app
        .detection
        .as_ref()
        .unwrap()
        .unsupported_inventory()
        .collect();
    assert_eq!(rows.len(), 4);
    assert!(
        rows.iter()
            .any(|(_, name)| name.contains("KB37") && name.contains("POD Studio KB37"))
    );
    assert!(rows.iter().any(|(_, name)| name.contains("0E41:FFFF")));
    for name in [
        "POD X3 — supported, connection pending",
        "POD X3 Live — supported, connection pending",
    ] {
        assert!(rows.iter().any(|(_, label)| label == name));
    }
    let _ = app
        .connection_inventory
        .attachment_for_test("8-5", "line6-unsupported");
    source.0.borrow_mut().usb.clear();
    app.next_detection = Instant::now();
    app.poll_detection(&ctx);
    assert_eq!(
        app.detection
            .as_ref()
            .unwrap()
            .unsupported_inventory()
            .count(),
        0
    );
    assert!(source.0.borrow().completed.is_empty());
}

#[test]
fn passive_x3_rows_render_pending_without_identity_jobs() {
    for (product, label) in [
        (0x414a, "POD X3 — supported, connection pending Connected"),
        (
            0x414b,
            "POD X3 Live — supported, connection pending Connected",
        ),
    ] {
        let (ctx, mut app, source) = fixture();
        let mut usb = SyntheticSysfs::new();
        usb.add_device("8-8", 0x0e41, product, "fixture", &[]);
        source.0.borrow_mut().usb = usb.usb_devices().unwrap();
        tick(&ctx, &mut app);
        let output = frame(&ctx, &mut app, vec![]);
        assert!(
            has_label(&output.shapes, label),
            "missing rendered row: {label}"
        );
        assert!(source.0.borrow().completed.is_empty());
        assert!(entries(&app).is_empty());
    }
}

fn frame(ctx: &egui::Context, app: &mut Workbench, events: Vec<egui::Event>) -> egui::FullOutput {
    ctx.run(
        egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1200.0, 820.0))),
            events,
            ..Default::default()
        },
        |ctx| app.render(ctx),
    )
}

fn tick(ctx: &egui::Context, app: &mut Workbench) {
    app.next_detection = Instant::now();
    frame(ctx, app, vec![]);
}

fn entries(app: &Workbench) -> Vec<(&'static str, TabId, &DeviceTab)> {
    app.tabs
        .entries
        .iter()
        .filter_map(|entry| {
            entry
                .device
                .as_ref()
                .map(|device| (entry.family.info().id, entry.id, device))
        })
        .collect()
}

fn detection_button(
    ctx: &egui::Context,
    app: &mut Workbench,
    button: &'static str,
) -> egui::FullOutput {
    if button == "retry-guitar" {
        app.tabs.active = None;
    }
    frame(ctx, app, vec![]);
    let pos = if button == "retry-guitar" {
        let id = ctx
            .data(|data| data.get_temp::<egui::Id>(egui::Id::new("test-home-retry-guitar")))
            .expect("retry on Home card");
        ctx.read_response(id)
            .expect("visible retry action")
            .rect
            .center()
    } else {
        app.detection_buttons[button].center()
    };
    let event = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    frame(ctx, app, vec![egui::Event::PointerMoved(pos), event(true)]);
    frame(ctx, app, vec![event(false)])
}

#[cfg(feature = "usb")]
fn home_retry_rect(ctx: &egui::Context) -> Rect {
    let id = ctx
        .data(|data| data.get_temp::<egui::Id>(egui::Id::new("test-home-retry-guitar")))
        .expect("Home retry");
    ctx.read_response(id).expect("rendered Home retry").rect
}

fn has_label(shapes: &[egui::epaint::ClippedShape], expected: &str) -> bool {
    fn matches(shape: &egui::Shape, expected: &str) -> bool {
        match shape {
            egui::Shape::Text(text) => text.galley.text() == expected,
            egui::Shape::Vec(shapes) => shapes.iter().any(|shape| matches(shape, expected)),
            _ => false,
        }
    }
    shapes.iter().any(|shape| matches(&shape.shape, expected))
}

// Each request has its own reply so the test can hold a sample while advancing
// actual Workbench frames through the production background inventory path.
type InventoryReply = std::sync::mpsc::Sender<Result<(Vec<UsbDevice>, u8), MetadataError>>;

struct HeldInventory {
    entered: std::sync::mpsc::Sender<InventoryReply>,
    address: std::cell::Cell<u8>,
}

impl OsMetadataSource for HeldInventory {
    fn usb_devices(&self) -> Result<Vec<UsbDevice>, MetadataError> {
        let (reply, result) = std::sync::mpsc::channel();
        self.entered.send(reply).expect("report inventory start");
        let (devices, address) = result
            .recv_timeout(Duration::from_secs(5))
            .expect("test did not release inventory")?;
        self.address.set(address);
        Ok(devices)
    }

    fn sound_cards(&self) -> Result<Vec<SoundCard>, MetadataError> {
        panic!("inventory cannot read sound-card metadata")
    }
}

impl PresenceSource for HeldInventory {
    fn attachment_routes(
        &self,
        device: &variax_workbench::device_probe::UsbDevice,
    ) -> variax_workbench::attachment_key::AttachmentRoutes {
        crate::editor::detection::fixture_routes(None, device)
    }

    fn metadata(&self) -> &dyn OsMetadataSource {
        self
    }

    fn usb_address(&self, _: &str) -> Option<u8> {
        Some(self.address.get())
    }
}

fn held_inventory_fixture() -> (
    egui::Context,
    Workbench,
    std::sync::mpsc::Receiver<InventoryReply>,
    Vec<UsbDevice>,
) {
    let (ctx, mut app, source) = fixture();
    source.usb(true, true);
    let devices = source.0.borrow().usb.clone();
    let (entered, started) = std::sync::mpsc::channel();
    app.detection = Some(DetectionService::background(Box::new(HeldInventory {
        entered,
        address: Default::default(),
    })));
    (ctx, app, started, devices)
}

fn drive_inventory(
    ctx: &egui::Context,
    app: &mut Workbench,
    mut done: impl FnMut(&Workbench) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(2);
    while !done(app) {
        assert!(Instant::now() < deadline, "inventory result did not arrive");
        frame(ctx, app, vec![]);
        std::thread::yield_now();
    }
}

#[test]
fn delayed_periodic_inventory_repaints_and_dispatches_help_without_another_scan() {
    let (ctx, mut app, started, devices) = held_inventory_fixture();
    tick(&ctx, &mut app);
    let reply = started.recv_timeout(Duration::from_secs(2)).unwrap();
    let output = frame(
        &ctx,
        &mut app,
        vec![egui::Event::Key {
            key: egui::Key::Questionmark,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    assert!(!output.shapes.is_empty());
    assert!(app.help, "normal frame accepted the Help shortcut");
    assert!(app.inventory_refresh.busy());
    tick(&ctx, &mut app);
    assert!(started.try_recv().is_err());
    assert!(entries(&app).is_empty());

    reply.send(Ok((devices, 10))).unwrap();
    drive_inventory(&ctx, &mut app, |app| !app.inventory_refresh.busy());
    assert_eq!(entries(&app)[0].0, "podxt");
    assert_eq!(entries(&app).len(), 1, "automatic scans do not open HD");
}

#[test]
fn confirmed_inventory_supersedes_an_old_snapshot_and_periodic_failure_retries() {
    let (ctx, mut app, started, devices) = held_inventory_fixture();
    tick(&ctx, &mut app);
    let receive = || started.recv_timeout(Duration::from_secs(2)).unwrap();
    receive().send(Ok((devices.clone(), 10))).unwrap();
    drive_inventory(&ctx, &mut app, |app| !app.inventory_refresh.busy());
    let original = entries(&app)[0].2.device.key.attachment.clone();

    tick(&ctx, &mut app);
    let stale = receive();
    detection_button(&ctx, &mut app, "detect");
    detection_button(&ctx, &mut app, "yes");
    assert!(app.detect_confirmation.is_none());
    assert!(started.try_recv().is_err());

    // The superseded sample sees an absence. It must never disconnect the
    // existing session or apply its mode to the next sample.
    stale.send(Ok((vec![], 0))).unwrap();
    let mut confirmed = None;
    drive_inventory(&ctx, &mut app, |app| {
        assert_eq!(entries(app)[0].2.connection, Connection::Present);
        assert_eq!(entries(app)[0].2.device.key.attachment, original);
        confirmed = started.try_recv().ok();
        confirmed.is_some()
    });
    confirmed.unwrap().send(Ok((devices.clone(), 10))).unwrap();
    drive_inventory(&ctx, &mut app, |app| !app.inventory_refresh.busy());
    assert_eq!(entries(&app)[0].2.device.key.attachment, original);
    assert_eq!(entries(&app).len(), 1);

    tick(&ctx, &mut app);
    receive()
        .send(Err(MetadataError::Unreadable("injected inventory".into())))
        .unwrap();
    drive_inventory(&ctx, &mut app, |app| !app.inventory_refresh.busy());
    assert_eq!(entries(&app)[0].2.connection, Connection::Uncertain);
    assert!(app.detection_status.is_some());
    assert!(app.next_detection > Instant::now());
    assert!(started.try_recv().is_err());

    tick(&ctx, &mut app);
    receive().send(Ok((devices, 11))).unwrap();
    drive_inventory(&ctx, &mut app, |app| !app.inventory_refresh.busy());
    let replacement = app.detection.as_ref().unwrap().attachment_key("8-2.1");
    assert_ne!(replacement, original);
    assert_eq!(replacement.usb_location(), Some(("8-2.1", 11)));
    assert!(app.detection_status.is_none());
}

#[test]
fn quitting_does_not_wait_for_a_passive_inventory_sample() {
    let (ctx, mut app, started, devices) = held_inventory_fixture();
    tick(&ctx, &mut app);
    let reply = started.recv_timeout(Duration::from_secs(2)).unwrap();
    let modifiers = egui::Modifiers::CTRL;
    let _ = ctx.run(
        egui::RawInput {
            modifiers,
            events: vec![egui::Event::Key {
                key: egui::Key::Q,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            }],
            ..Default::default()
        },
        |ctx| app.render(ctx),
    );
    assert!(app.permit_close);
    assert!(app.inventory_refresh.busy());
    reply.send(Ok((devices, 10))).unwrap();
    frame(&ctx, &mut app, vec![]);
    assert!(entries(&app).is_empty());
}

#[test]
fn passive_pod_inventory_stays_visible_without_interfaces_or_access() {
    let (ctx, mut app, source) = fixture();
    source.usb(true, false);
    source.0.borrow_mut().registry_id = Some(30);
    source.0.borrow_mut().interfaces_unavailable = true;
    tick(&ctx, &mut app);
    let tabs = entries(&app);
    assert_eq!(tabs.len(), 1);
    let (family, tab, device) = tabs[0];
    assert_eq!(family, "podxt");
    assert_eq!(device.device.support, DeviceSupport::UsbOnly);
    assert!(device.verified_attachment().is_none());
    let key = device.device.key.attachment.clone();
    source.0.borrow_mut().results.insert(
        key.clone(),
        SimulatedOutcome::Finished {
            pod_firmware: None,
            guitar: SimulatedGuitar::Unavailable("macOS reports the device is busy".into()),
        },
    );

    tick(&ctx, &mut app);
    assert!(source.0.borrow().completed.is_empty());
    source.0.borrow_mut().interfaces_unavailable = false;
    tick(&ctx, &mut app);
    let (_, same_tab, busy_device) = entries(&app)[0];
    assert_eq!(same_tab, tab);
    assert_eq!(busy_device.device.key.attachment, key);
    assert_eq!(busy_device.device.support, DeviceSupport::UsbOnly);
    assert!(busy_device.verified_attachment().is_none());
    assert_eq!(source.0.borrow().completed.len(), 1);
    source.0.borrow_mut().interfaces_unavailable = true;
    tick(&ctx, &mut app);
    source.guitar(key);
    source.0.borrow_mut().interfaces_unavailable = false;
    tick(&ctx, &mut app);
    assert_eq!(source.0.borrow().completed.len(), 1);
    assert!(entries(&app)[0].2.verified_attachment().is_none());
}

#[test]
fn passive_readiness_reason_updates_without_an_identity_job() {
    let (ctx, mut app, source) = fixture();
    source.usb(true, false);
    source.0.borrow_mut().registry_id = Some(30);
    source.0.borrow_mut().interfaces_unavailable = true;

    for reason in [
        "PODxt Live detected. USB route unavailable in this scan.",
        "PODxt Live detected. USB interface 1 was absent from this scan.",
    ] {
        source.0.borrow_mut().readiness_reason = Some(reason.into());
        tick(&ctx, &mut app);
        let (_, _, entry) = entries(&app)[0];
        assert_eq!(entry.device.support, DeviceSupport::UsbOnly);
        assert_eq!(entry.device.guitar_status.as_deref(), Some(reason));
        let output = frame(&ctx, &mut app, vec![]);
        assert!(has_label(&output.shapes, "USB identity unverified"));
        assert!(has_label(&output.shapes, reason));
    }
    assert!(source.0.borrow().completed.is_empty());
}

#[test]
fn passive_publication_text_gives_way_to_the_identity_result() {
    let (ctx, mut app, source) = fixture();
    source.usb(true, false);
    source.0.borrow_mut().registry_id = Some(30);
    let ready = "PODxt Live detected. USB interfaces 0 and 1 are published. Identity unverified.";
    source.0.borrow_mut().readiness_reason = Some(ready.into());

    tick(&ctx, &mut app);
    assert_eq!(
        entries(&app)[0].2.device.guitar_status.as_deref(),
        Some(ready)
    );

    let attached = app.detection.as_ref().unwrap().attachment_key("8-2.1");
    source.guitar(attached);
    tick(&ctx, &mut app);
    assert_ne!(
        entries(&app)[0].2.device.guitar_status.as_deref(),
        Some(ready)
    );
    assert_eq!(source.0.borrow().completed.len(), 1);
}

#[test]
fn passive_inventory_replacement_drops_stale_identity_at_the_same_path_and_address() {
    let (ctx, mut app, source) = fixture();
    source.usb(true, false);
    source.0.borrow_mut().registry_id = Some(30);
    tick(&ctx, &mut app);
    let old = app.detection.as_ref().unwrap().attachment_key("8-2.1");
    source.guitar(old.clone());

    source.0.borrow_mut().registry_id = Some(31);
    tick(&ctx, &mut app);
    let new = app.detection.as_ref().unwrap().attachment_key("8-2.1");
    assert_ne!(new, old);
    assert_eq!(new.usb_location(), old.usb_location());
    assert!(source.0.borrow().completed.is_empty());
    assert_eq!(entries(&app).len(), 1);
    assert!(entries(&app)[0].2.verified_attachment().is_none());
    assert_eq!(entries(&app)[0].2.connection, Connection::Disconnected);
    let visible = frame(&ctx, &mut app, vec![]);
    assert!(has_label(
        &visible.shapes,
        "Checking PODxt Live identity on USB interface 0…"
    ));
}

#[test]
fn usb_hotplug_opens_one_pod_tab_and_detaches_it_on_removal() {
    let (ctx, mut app, source) = fixture();
    tick(&ctx, &mut app);
    assert!(app.tabs.entries.is_empty());

    source.usb(true, false);
    tick(&ctx, &mut app);
    let tabs = entries(&app);
    assert_eq!(tabs.len(), 1);
    let (family, id, device) = tabs[0];
    assert_eq!(family, "podxt");
    assert_eq!(device.device.support, DeviceSupport::IdentityPending);
    assert_eq!(device.status(), "USB detected · identity pending");
    let first_key = device.device.key.clone();

    tick(&ctx, &mut app);
    assert_eq!(entries(&app)[0].1, id);
    assert_eq!(entries(&app).len(), 1);

    source.usb(false, false);
    tick(&ctx, &mut app);
    assert_eq!(entries(&app)[0].2.connection, Connection::Disconnected);

    source.usb(true, false);
    tick(&ctx, &mut app);
    assert_eq!(entries(&app).len(), 1);
    assert_eq!(entries(&app)[0].2.connection, Connection::Disconnected);
    let next = app.detection.as_ref().unwrap().attachment_key("8-2.1");
    source.finish(next, SimulatedGuitar::Silent);
    tick(&ctx, &mut app);
    let tabs = entries(&app);
    assert_eq!(tabs.len(), 1);
    assert_eq!(tabs[0].1, id);
    assert_eq!(tabs[0].2.connection, Connection::Present);
    assert_ne!(tabs[0].2.device.key, first_key);
}

#[test]
fn reconnect_uses_disconnect_order_and_leaves_other_tabs_offline() {
    let (ctx, mut app, source) = fixture();
    source.usb_paths(&["8-2.1", "8-3.1"], false);
    tick(&ctx, &mut app);
    let tabs = entries(&app);
    let first = tabs[0].1;
    let second = tabs[1].1;
    source.finish(
        tabs[0].2.device.key.attachment.clone(),
        SimulatedGuitar::Silent,
    );
    source.finish(
        tabs[1].2.device.key.attachment.clone(),
        SimulatedGuitar::Silent,
    );
    tick(&ctx, &mut app);
    tick(&ctx, &mut app);

    // Disconnect the most recently opened tab first.
    source.usb_paths(&["8-2.1"], false);
    tick(&ctx, &mut app);
    assert_eq!(entries(&app)[1].2.connection, Connection::Disconnected);
    source.usb_paths(&[], false);
    tick(&ctx, &mut app);
    assert_eq!(entries(&app)[0].2.connection, Connection::Disconnected);

    source.usb_paths(&["8-4.1"], false);
    tick(&ctx, &mut app);
    assert_eq!(entries(&app).len(), 2);
    let key = app.detection.as_ref().unwrap().attachment_key("8-4.1");
    source.finish(key, SimulatedGuitar::Silent);
    tick(&ctx, &mut app);
    let tabs = entries(&app);
    assert_eq!(tabs.len(), 2);
    assert_eq!(
        (tabs[0].1, tabs[0].2.connection),
        (first, Connection::Present)
    );
    assert_eq!(
        (tabs[1].1, tabs[1].2.connection),
        (second, Connection::Disconnected)
    );
}

#[test]
fn verified_identity_opens_variax_without_duplicate_or_stealing_focus() {
    let (ctx, mut app, source) = fixture();
    app.new_tab(registry::LEGACY_STARTUP);
    let offline = app.tabs.active;
    source.usb(true, false);
    tick(&ctx, &mut app);
    let parent = entries(&app)[0].2.device.key.attachment.clone();
    source.guitar(parent);
    tick(&ctx, &mut app);

    let tabs = entries(&app);
    assert_eq!(tabs.len(), 2);
    assert_eq!(tabs[1].0, "variax");
    assert_eq!(tabs[1].2.status(), "Identity verified · firmware 3.10");
    assert_eq!(app.tabs.active, offline);
    assert_eq!(app.tabs.entries.len(), 3);
    let id = tabs[1].1;
    tick(&ctx, &mut app);
    assert_eq!(entries(&app)[1].1, id);
}

#[test]
fn detect_defaults_to_no_and_keeps_hd500x_out_after_confirmation() {
    let (ctx, mut app, source) = fixture();
    source.usb(true, true);
    tick(&ctx, &mut app);
    source.guitar(entries(&app)[0].2.device.key.attachment.clone());
    tick(&ctx, &mut app);
    assert_eq!(
        entries(&app).iter().map(|tab| tab.0).collect::<Vec<_>>(),
        ["podxt", "variax"]
    );

    detection_button(&ctx, &mut app, "detect");
    assert!(app.detect_confirmation.is_some());
    let output = frame(&ctx, &mut app, vec![]);
    assert!(has_label(
        &output.shapes,
        "Tested on Linux: PODxt Live 3.01 and Variax 600 3.10."
    ));
    let reads = source.0.borrow().reads;
    frame(
        &ctx,
        &mut app,
        vec![egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        }],
    );
    assert!(app.detect_confirmation.is_none());
    assert_eq!(source.0.borrow().reads, reads);

    detection_button(&ctx, &mut app, "detect");
    detection_button(&ctx, &mut app, "yes");
    assert!(app.detect_confirmation.is_none());
    assert_eq!(source.0.borrow().reads, reads + 1);
    let tabs = entries(&app);
    assert_eq!(
        tabs.iter().map(|tab| tab.0).collect::<Vec<_>>(),
        ["podxt", "variax"]
    );
    assert_eq!(app.tabs.active, Some(tabs[0].1));
}

#[test]
fn hd500x_only_inventory_does_not_open_a_tab_after_confirmation() {
    let (ctx, mut app, source) = fixture();
    source.usb(false, true);
    tick(&ctx, &mut app);
    assert!(app.tabs.entries.is_empty());
    detection_button(&ctx, &mut app, "start-detect");
    detection_button(&ctx, &mut app, "yes");
    assert!(app.tabs.entries.is_empty());
    let output = frame(&ctx, &mut app, vec![]);
    assert!(!has_label(&output.shapes, "POD HD500X Connected"));
}

#[test]
fn dirty_disconnect_keeps_the_editor_until_the_user_closes_it() {
    let (ctx, mut app, source) = fixture();
    source.usb(true, false);
    tick(&ctx, &mut app);
    let pod = entries(&app)[0].1;
    let old_parent = entries(&app)[0].2.device.key.attachment.clone();
    source.guitar(old_parent.clone());
    tick(&ctx, &mut app);
    let guitar = entries(&app)[1].1;
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/editor-preset.vwm");
    app.with_tab(guitar, |entry, _| {
        let editor = entry.editor.as_mut() as &mut dyn std::any::Any;
        let guitar = editor.downcast_mut::<VariaxEditor>().unwrap();
        guitar.load(&path);
        guitar.change(|preset| preset.rename("Unsaved guitar"));
    });
    app.tabs.active = Some(guitar);

    source.usb(false, false);
    tick(&ctx, &mut app);
    assert_eq!(app.tabs.active, Some(guitar));
    assert_eq!(entries(&app).len(), 2);
    app.close_tab(pod, &ctx);
    assert_eq!(entries(&app).len(), 1);
    assert_eq!(entries(&app)[0].2.connection, Connection::Disconnected);
    assert!(app.variax().dirty());

    source.usb(true, false);
    tick(&ctx, &mut app);
    assert_eq!(entries(&app).len(), 2);
    let new_parent = entries(&app)[1].2.device.key.attachment.clone();
    assert_ne!(old_parent, new_parent);
    source.guitar(new_parent);
    tick(&ctx, &mut app);
    let tabs = entries(&app);
    assert_eq!(tabs.len(), 2);
    assert_eq!(tabs[0].1, guitar);
    assert_eq!(tabs[0].2.connection, Connection::Present);
    assert_eq!(app.tabs.active, Some(guitar));
    assert_eq!(
        app.variax().document.as_ref().unwrap().preset().name(),
        "Unsaved guitar"
    );
    assert!(!has_label(
        &frame(&ctx, &mut app, vec![]).shapes,
        "Reconnected. Your unsaved edits are kept; nothing was sent."
    ));
    assert!(app.variax().read_worker.is_none());
    assert_eq!(source.0.borrow().completed.len(), 2);
    app.tabs.entries[0].editor.undo();
    assert_ne!(
        app.variax().document.as_ref().unwrap().preset().name(),
        "Unsaved guitar"
    );
    app.tabs.entries[0].editor.redo();
    assert_eq!(
        app.variax().document.as_ref().unwrap().preset().name(),
        "Unsaved guitar"
    );

    app.close_tab(guitar, &ctx);
    assert_eq!(app.closing_tab, Some(guitar));
    super::super::tests::click_prompt(&ctx, &mut app, "discard");
    assert!(app.tabs.index(guitar).is_none());
}

#[test]
fn unreadable_or_ambiguous_snapshots_keep_connected_tabs_until_a_valid_snapshot() {
    let (ctx, mut app, source) = fixture();
    source.usb(true, false);
    tick(&ctx, &mut app);
    let id = entries(&app)[0].1;

    source.0.borrow_mut().fail = true;
    tick(&ctx, &mut app);
    assert_eq!(entries(&app)[0].2.connection, Connection::Uncertain);
    assert!(app.detection_status.is_some());

    source.0.borrow_mut().fail = false;
    let duplicate = source.0.borrow().usb[0].clone();
    source.0.borrow_mut().usb.push(duplicate);
    tick(&ctx, &mut app);
    assert_eq!(entries(&app).len(), 1);
    assert_eq!(entries(&app)[0].2.connection, Connection::Uncertain);

    source.usb(true, false);
    tick(&ctx, &mut app);
    assert_eq!(entries(&app)[0].1, id);
    assert_eq!(entries(&app)[0].2.connection, Connection::Present);
    assert!(app.detection_status.is_none());
}

#[test]
fn guitar_dismissal_without_a_library_lasts_for_the_podxt_usb_attachment() {
    let (ctx, mut app, source) = fixture();
    source.usb(true, false);
    tick(&ctx, &mut app);
    let parent = entries(&app)[0].2.device.key.attachment.clone();
    source.guitar(parent.clone());
    tick(&ctx, &mut app);
    let (_, id, device) = entries(&app)[1];
    let old_key = device.device.key.clone();
    app.close_tab(id, &ctx);
    tick(&ctx, &mut app);
    assert_eq!(entries(&app).len(), 1);

    source.finish(parent.clone(), SimulatedGuitar::Silent);
    app.refresh_guitar(&ctx, &parent);
    source.guitar(parent.clone());
    app.refresh_guitar(&ctx, &parent);
    assert_eq!(entries(&app).len(), 1, "same attachment remains dismissed");

    source.notice(&parent, SimulatedNotice::Disconnected);
    tick(&ctx, &mut app);
    source.notice(&parent, SimulatedNotice::Connected);
    source.guitar(parent.clone());
    tick(&ctx, &mut app);
    assert_eq!(entries(&app).len(), 1);
    let (_, offered) = app.guitar_editor_offers().next().unwrap();
    assert_ne!(*offered, old_key);
    assert_eq!(offered.attachment, parent);

    source.usb(false, false);
    tick(&ctx, &mut app);
    source.usb(true, false);
    tick(&ctx, &mut app);
    let new_parent = app.detection.as_ref().unwrap().attachment_key("8-2.1");
    assert_ne!(new_parent, parent);
    source.guitar(new_parent.clone());
    tick(&ctx, &mut app);
    assert_eq!(entries(&app).len(), 2);
    assert_eq!(entries(&app)[1].2.device.key.attachment, new_parent);
    assert!(app.guitar_editor_offers().next().is_none());
}

#[test]
fn expected_cached_bridge_binding_only_shows_the_pod_while_checking() {
    let (ctx, mut app, source) = fixture();
    source.usb(true, false);
    source.0.borrow_mut().usb[0].interfaces.push(UsbInterface {
        number: 1,
        driver: Some("snd-usb-variax".into()),
    });

    tick(&ctx, &mut app);
    let tabs = entries(&app);
    assert_eq!(tabs.len(), 1);
    assert_eq!(tabs[0].0, "podxt");
    assert_eq!(
        tabs[0].2.device.guitar_status.as_deref(),
        Some("Checking PODxt Live identity…")
    );
    let parent = tabs[0].2.device.key.attachment.clone();
    source.finish(parent.clone(), SimulatedGuitar::Silent);
    tick(&ctx, &mut app);
    let tabs = entries(&app);
    assert_eq!(tabs.len(), 1);
    assert_eq!(tabs[0].2.device.guitar_status, None);
    assert!(!tabs[0].2.device.refresh_guitar);
    source.guitar(parent);
    tick(&ctx, &mut app);
    assert_eq!(entries(&app).len(), 1);
    assert_eq!(source.0.borrow().completed.len(), 1);
}

#[test]
fn preflight_or_local_contention_stays_in_checking_status() {
    let (ctx, mut app, source) = fixture();
    source.usb(true, false);
    tick(&ctx, &mut app);
    let key = entries(&app)[0].2.device.key.attachment.clone();
    source
        .0
        .borrow_mut()
        .results
        .insert(key, SimulatedOutcome::Deferred);
    tick(&ctx, &mut app);
    assert_eq!(
        entries(&app)[0].2.device.guitar_status.as_deref(),
        Some("Checking PODxt Live identity…")
    );
}

#[test]
fn refresh_button_waits_while_the_rig_is_busy_and_opens_only_after_verification() {
    let (ctx, mut app, source) = fixture();
    source.usb(true, false);
    tick(&ctx, &mut app);
    let attachment = entries(&app)[0].2.device.key.attachment.clone();
    source.finish(
        attachment.clone(),
        SimulatedGuitar::Unavailable("injected identity failure".into()),
    );
    tick(&ctx, &mut app);
    source
        .0
        .borrow_mut()
        .results
        .insert(attachment.clone(), SimulatedOutcome::OtherProcessBusy);
    detection_button(&ctx, &mut app, "retry-guitar");
    assert_eq!(entries(&app).len(), 1);
    let pod = entries(&app)[0].2;
    assert_eq!(
        pod.device.guitar_status.as_deref(),
        Some("Guitar: checking… (waiting for the rig)")
    );
    assert!(!pod.device.refresh_guitar);
    source.guitar(attachment);
    tick(&ctx, &mut app);
    assert_eq!(entries(&app).len(), 2);
    assert_eq!(
        entries(&app)[1].2.device.support,
        DeviceSupport::Verified("3.10")
    );
    tick(&ctx, &mut app);
    assert_eq!(source.0.borrow().completed.len(), 3);
}

#[test]
fn refresh_silence_withdraws_verification_and_keeps_last_identity_as_history() {
    let (ctx, mut app, source) = fixture();
    source.usb(true, false);
    tick(&ctx, &mut app);
    let attachment = entries(&app)[0].2.device.key.attachment.clone();
    source.guitar(attachment.clone());
    tick(&ctx, &mut app);
    let guitar = entries(&app)[1].1;

    app.refresh_guitar(&ctx, &attachment);
    assert_eq!(
        entries(&app)[1].2.device.support,
        DeviceSupport::Refreshing("3.10")
    );
    source.finish(attachment, SimulatedGuitar::Silent);
    tick(&ctx, &mut app);
    let tabs = entries(&app);
    assert_eq!(tabs[1].1, guitar);
    assert_eq!(tabs[1].2.device.support, DeviceSupport::PresenceUncertain);
    assert!(tabs[1].2.verified_attachment().is_none());
    let status = tabs[0].2.device.guitar_status.as_deref().unwrap();
    assert!(status.contains("checking again"));
    assert!(status.contains("last verified Variax 600 3.10"));
}

#[test]
fn cleanup_failure_suspends_refresh_and_stale_replies_do_not_open_guitar_tabs() {
    let (ctx, mut app, source) = fixture();
    source.usb(true, false);
    tick(&ctx, &mut app);
    let old = entries(&app)[0].2.device.key.attachment.clone();
    source.finish(old.clone(), SimulatedGuitar::CleanupFailed);
    tick(&ctx, &mut app);
    let pod = entries(&app)[0].2;
    assert!(
        pod.device
            .guitar_status
            .as_ref()
            .unwrap()
            .contains("cleanup failed")
    );
    assert!(!pod.device.refresh_guitar);
    app.refresh_guitar(&ctx, &old);
    source.guitar(old);
    tick(&ctx, &mut app);
    assert_eq!(entries(&app).len(), 1);

    source.usb(false, false);
    tick(&ctx, &mut app);
    source.usb(true, false);
    tick(&ctx, &mut app);
    assert_eq!(entries(&app).len(), 1);
    let new = app.detection.as_ref().unwrap().attachment_key("8-2.1");
    source.finish(
        new.clone(),
        SimulatedGuitar::Unavailable("Linux refused the open.".into()),
    );
    tick(&ctx, &mut app);
    assert_eq!(entries(&app).len(), 1);
    source.guitar(new.clone());
    app.refresh_guitar(&ctx, &new);
    assert_eq!(entries(&app).len(), 2);
}

#[test]
fn pod_notices_trigger_identity_and_duplicates_do_not_recheck() {
    let (ctx, mut app, source) = fixture();
    source.usb(true, false);
    tick(&ctx, &mut app);
    let attachment = entries(&app)[0].2.device.key.attachment.clone();
    source.finish(attachment.clone(), SimulatedGuitar::Silent);
    tick(&ctx, &mut app);

    source.notice(&attachment, SimulatedNotice::Connected);
    tick(&ctx, &mut app);
    assert_eq!(entries(&app).len(), 1, "a notice alone cannot add a tab");
    assert_eq!(entries(&app)[0].2.device.guitar_status, None);
    source.guitar(attachment.clone());
    tick(&ctx, &mut app);
    let tabs = entries(&app);
    let pod = tabs[0].1;
    let pod_key = tabs[0].2.device.key.clone();
    let guitar = tabs[1].1;
    let original = tabs[1].2.device.key.clone();
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/editor-preset.vwm");
    app.with_tab(guitar, |entry, _| {
        let editor = entry.editor.as_mut() as &mut dyn std::any::Any;
        let editor = editor.downcast_mut::<VariaxEditor>().unwrap();
        editor.load(&file);
        editor.change(|preset| preset.rename("Unsaved model"));
    });
    assert_eq!(source.0.borrow().completed.len(), 2);

    source.notice(&attachment, SimulatedNotice::Connected);
    tick(&ctx, &mut app);
    assert_eq!(source.0.borrow().completed.len(), 2);
    assert_eq!(
        entries(&app)[1].2.device.support,
        DeviceSupport::Verified("3.10")
    );

    source.notice(&attachment, SimulatedNotice::Disconnected);
    source.guitar(attachment.clone());
    tick(&ctx, &mut app);
    let tabs = entries(&app);
    assert_eq!(tabs[0].1, pod);
    assert_eq!(tabs[0].2.device.key, pod_key);
    assert_eq!(tabs[0].2.device.support, DeviceSupport::Verified("3.01"));
    assert_eq!(
        tabs[0].2.device.guitar_status.as_deref(),
        Some("Guitar: disconnected · last verified Variax 600 3.10")
    );
    assert_eq!(tabs[1].1, guitar);
    assert_eq!(tabs[1].2.connection, Connection::Disconnected);
    assert!(tabs[1].2.verified_attachment().is_none());
    assert!(app.verified_backup_guitar().is_none());

    source.notice(&attachment, SimulatedNotice::Disconnected);
    for _ in 0..3 {
        tick(&ctx, &mut app);
    }
    assert_eq!(source.0.borrow().completed.len(), 2);
    assert_eq!(entries(&app)[1].2.connection, Connection::Disconnected);

    source.notice(&attachment, SimulatedNotice::Connected);
    tick(&ctx, &mut app);
    let tabs = entries(&app);
    assert_eq!(source.0.borrow().completed.len(), 3);
    assert_eq!(tabs.len(), 2);
    assert_eq!(tabs[0].1, pod);
    assert_eq!(tabs[0].2.device.key, pod_key);
    assert_eq!(tabs[1].1, guitar);
    assert_eq!(tabs[1].2.connection, Connection::Present);
    assert_eq!(tabs[1].2.device.key.attachment, attachment);
    assert_ne!(tabs[1].2.device.key, original);
    assert_eq!(
        app.variax().document.as_ref().unwrap().preset().name(),
        "Unsaved model"
    );

    // A disconnect and reconnect in one read window still recheck once.
    source.notice(&attachment, SimulatedNotice::Disconnected);
    source.notice(&attachment, SimulatedNotice::Connected);
    source.guitar(attachment.clone());
    tick(&ctx, &mut app);
    assert_eq!(source.0.borrow().completed.len(), 4);
    tick(&ctx, &mut app);
    assert_eq!(source.0.borrow().completed.len(), 4);
}

#[test]
fn linux_return_waits_for_the_rig_and_uses_one_guitar_identity() {
    use super::super::detection::SimulatedJobKind;

    let (ctx, mut app, source) = fixture();
    source.usb(true, false);
    tick(&ctx, &mut app);
    let attachment = entries(&app)[0].2.device.key.attachment.clone();
    source.guitar(attachment.clone());
    tick(&ctx, &mut app);
    source.notice(&attachment, SimulatedNotice::Disconnected);
    tick(&ctx, &mut app);

    source.notice(&attachment, SimulatedNotice::Connected);
    source
        .0
        .borrow_mut()
        .results
        .insert(attachment.clone(), SimulatedOutcome::OtherProcessBusy);
    tick(&ctx, &mut app);
    assert_eq!(entries(&app)[1].2.connection, Connection::Disconnected);
    assert!(
        entries(&app)[0]
            .2
            .device
            .guitar_status
            .as_ref()
            .unwrap()
            .contains("waiting for the rig")
    );

    source.notice(&attachment, SimulatedNotice::Connected);
    source.guitar(attachment.clone());
    tick(&ctx, &mut app);
    assert_eq!(entries(&app)[1].2.connection, Connection::Present);
    source.guitar(attachment);
    tick(&ctx, &mut app);
    assert_eq!(
        source
            .0
            .borrow()
            .completed
            .iter()
            .map(|job| job.kind)
            .collect::<Vec<_>>(),
        [
            SimulatedJobKind::Initial,
            SimulatedJobKind::VerifyGuitarOnReturn, // Lock busy, so no exchange.
            SimulatedJobKind::VerifyGuitarOnReturn,
        ]
    );
}

#[test]
fn linux_loss_cancels_a_queued_busy_return_and_stale_attachment_notices_are_ignored() {
    let (ctx, mut app, source) = fixture();
    source.usb(true, false);
    tick(&ctx, &mut app);
    let old = entries(&app)[0].2.device.key.attachment.clone();
    source.guitar(old.clone());
    tick(&ctx, &mut app);

    source.notice(&old, SimulatedNotice::Disconnected);
    source.notice(&old, SimulatedNotice::Connected);
    source
        .0
        .borrow_mut()
        .results
        .insert(old.clone(), SimulatedOutcome::Deferred);
    tick(&ctx, &mut app);
    assert_eq!(source.0.borrow().completed.len(), 2);

    source.notice(&old, SimulatedNotice::Disconnected);
    source.guitar(old.clone());
    tick(&ctx, &mut app);
    assert_eq!(source.0.borrow().completed.len(), 2);
    assert_eq!(entries(&app)[1].2.connection, Connection::Disconnected);

    source.0.borrow_mut().address = Some(11);
    tick(&ctx, &mut app);
    let new = app.detection.as_ref().unwrap().attachment_key("8-2.1");
    assert_ne!(new, old);
    source.guitar(new.clone());
    tick(&ctx, &mut app);
    source.notice(&old, SimulatedNotice::Disconnected);
    source.notice(&old, SimulatedNotice::Connected);
    source.guitar(new.clone());
    tick(&ctx, &mut app);
    assert_eq!(source.0.borrow().completed.len(), 3);
    assert_eq!(entries(&app)[1].2.device.key.attachment, new);
    assert_eq!(entries(&app)[1].2.connection, Connection::Present);
}

#[test]
fn linux_explicit_refresh_can_recover_when_no_return_notice_arrives() {
    let (ctx, mut app, source) = fixture();
    source.usb(true, false);
    tick(&ctx, &mut app);
    let attachment = entries(&app)[0].2.device.key.attachment.clone();
    source.guitar(attachment.clone());
    tick(&ctx, &mut app);

    source.notice(&attachment, SimulatedNotice::Disconnected);
    tick(&ctx, &mut app);
    assert_eq!(entries(&app)[1].2.connection, Connection::Disconnected);
    source.guitar(attachment.clone());
    app.refresh_guitar(&ctx, &attachment);
    assert_eq!(entries(&app)[1].2.connection, Connection::Present);

    source.notice(&attachment, SimulatedNotice::Disconnected);
    tick(&ctx, &mut app);
    assert_eq!(entries(&app)[1].2.connection, Connection::Disconnected);
    assert_eq!(source.0.borrow().completed.len(), 2);
}

fn unverified_guitar(revision: &[u8; 4]) -> SimulatedGuitar {
    let mut reply = variax_workbench::identity_stage::guitar_reply();
    reply[12..16].copy_from_slice(revision);
    let identity = line6_devices::identity::Identity::parse(&reply).unwrap();
    SimulatedGuitar::Unverified(
        variax_workbench::identity_stage::UnverifiedGuitarReply::from_identity(&identity).unwrap(),
    )
}

fn unverified_bass() -> SimulatedGuitar {
    let mut reply = variax_workbench::identity_stage::guitar_reply();
    reply[10] = 6;
    reply[12..16].copy_from_slice(b"0201");
    let identity = line6_devices::identity::Identity::parse(&reply).unwrap();
    SimulatedGuitar::Unverified(
        variax_workbench::identity_stage::UnverifiedGuitarReply::from_identity(&identity).unwrap(),
    )
}

#[test]
fn bass_gui_read_controls_route_to_fresh_file_pickers_and_cancel_offline() {
    let (ctx, mut app, source) = fixture();
    source.usb(true, false);
    tick(&ctx, &mut app);
    let parent = entries(&app)[0].2.device.key.attachment.clone();
    source.finish(parent, unverified_bass());
    tick(&ctx, &mut app);

    let bass = entries(&app)
        .into_iter()
        .find(|(family, _, _)| *family == "variax")
        .expect("simulated Bass connection");
    assert!(matches!(
        bass.2.device.support,
        DeviceSupport::UnverifiedGuitarFirmware(notice)
            if notice.identity_details() == (7, 6, Some((2, 1)))
    ));
    app.startup_connection = false;
    app.connections.dismiss();
    app.tabs.active = None;
    let completed = source.0.borrow().completed.len();
    app.dialogs = Box::new(FakeDialogs {
        save: [None, None, None].into(),
        ..Default::default()
    });

    let initial = frame(&ctx, &mut app, vec![]);
    for label in ["Read active buffer…", "Read one slot…", "Read all slots…"] {
        assert!(
            has_label(&initial.shapes, label),
            "missing GUI action {label}"
        );
    }
    assert!(!has_label(
        &initial.shapes,
        "Variax Bass reads are unavailable in this build."
    ));

    click_sync_label(&ctx, &mut app, "Read active buffer…");
    app.poll_picker(&ctx);
    assert!(!app.picker.is_open());

    click_sync_label(&ctx, &mut app, "Read one slot…");
    let menu = frame(&ctx, &mut app, vec![]);
    assert!(has_label(&menu.shapes, "U1 green"));
    click_sync_label(&ctx, &mut app, "U1 green");
    app.poll_picker(&ctx);
    assert!(!app.picker.is_open());

    click_sync_label(&ctx, &mut app, "Read all slots…");
    app.poll_picker(&ctx);
    assert!(!app.picker.is_open());
    assert!(app.bass_read_job.is_none());

    let directory = tempfile::tempdir().unwrap();
    let existing = directory.path().join("existing.json");
    let original = b"keep this capture";
    fs::write(&existing, original).unwrap();
    for action in ["Read active buffer…", "Read all slots…"] {
        app.dialogs = Box::new(FakeDialogs {
            save: [Some(existing.clone())].into(),
            ..Default::default()
        });
        click_sync_label(&ctx, &mut app, action);
        app.poll_picker(&ctx);
        for _ in 0..1000 {
            app.poll_bass_read(&ctx);
            if app.bass_read_job.is_none() {
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(app.bass_read_job.is_none(), "{action} did not finish");
        assert_eq!(fs::read(&existing).unwrap(), original);
        assert_eq!(
            app.shell_error.as_deref(),
            Some("Choose a new file for the Variax Bass capture.")
        );
    }
    assert_eq!(source.0.borrow().completed.len(), completed);
}

/// A connected Bass 705 beside its PODxt Live, with no result pending.
fn connected_bass() -> (egui::Context, Workbench, FakePresence) {
    let (ctx, mut app, source) = fixture();
    app.startup_connection = true;
    source.usb(true, false);
    tick(&ctx, &mut app);
    let parent = app.detection.as_ref().unwrap().attachment_key("8-2.1");
    source.finish(parent, unverified_bass());
    tick(&ctx, &mut app);
    (ctx, app, source)
}

fn bass_label_count(shapes: &[egui::epaint::ClippedShape], expected: &str) -> usize {
    fn count(shape: &egui::Shape, expected: &str) -> usize {
        match shape {
            egui::Shape::Text(text) => usize::from(text.galley.text() == expected),
            egui::Shape::Vec(shapes) => shapes.iter().map(|shape| count(shape, expected)).sum(),
            _ => 0,
        }
    }
    shapes
        .iter()
        .map(|shape| count(&shape.shape, expected))
        .sum()
}

const BASS_READS: [&str; 3] = ["Read active buffer…", "Read one slot…", "Read all slots…"];

#[test]
fn bass_connection_screen_offers_its_reads_before_entering_the_workbench() {
    let (ctx, mut app, source) = connected_bass();
    let completed = source.0.borrow().completed.len();
    let view = frame(&ctx, &mut app, vec![]);
    assert!(app.startup_connection);
    for label in ["Variax Bass 705 Connected", "Read-only device access"]
        .into_iter()
        .chain(BASS_READS)
    {
        assert!(has_label(&view.shapes, label), "missing {label}");
    }
    for stale in [
        "Unverified firmware",
        "Unverified firmware · offline editing",
    ] {
        assert!(!has_label(&view.shapes, stale), "still shows {stale}");
    }

    // Cancelling the file picker reads nothing and stays on this screen.
    app.dialogs = Box::new(FakeDialogs {
        save: [None, None, None].into(),
        ..Default::default()
    });
    click_sync_label(&ctx, &mut app, "Read active buffer…");
    frame(&ctx, &mut app, vec![]);
    assert!(!app.picker.is_open());
    click_sync_label(&ctx, &mut app, "Read one slot…");
    click_sync_label(&ctx, &mut app, "U1 green");
    frame(&ctx, &mut app, vec![]);
    assert!(!app.picker.is_open());
    click_sync_label(&ctx, &mut app, "Read all slots…");
    frame(&ctx, &mut app, vec![]);
    assert!(!app.picker.is_open());
    assert!(app.bass_read_job.is_none());
    assert!(app.bass_read_result.is_none());
    assert!(app.startup_connection);

    // A refused destination reports on the card without leaving the screen.
    let directory = tempfile::tempdir().unwrap();
    let existing = directory.path().join("existing.json");
    fs::write(&existing, b"keep this capture").unwrap();
    app.dialogs = Box::new(FakeDialogs {
        save: [Some(existing.clone())].into(),
        ..Default::default()
    });
    click_sync_label(&ctx, &mut app, "Read active buffer…");
    for _ in 0..1000 {
        frame(&ctx, &mut app, vec![]);
        if app.bass_read_result.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    let refused = frame(&ctx, &mut app, vec![]);
    assert!(has_label(
        &refused.shapes,
        "Choose a new file for the Variax Bass capture."
    ));
    assert_eq!(fs::read(&existing).unwrap(), b"keep this capture");
    assert!(app.startup_connection);
    assert_eq!(source.0.borrow().completed.len(), completed);
}

#[test]
fn bass_reads_follow_the_bass_from_the_connection_window_to_home_and_away() {
    let (ctx, mut app, source) = connected_bass();
    app.startup_connection = false;
    app.tabs.active = None;
    // Home and the connection window each carry the controls. The window's
    // first pass only measures it.
    frame(&ctx, &mut app, vec![]);
    let both = frame(&ctx, &mut app, vec![]);
    for label in BASS_READS {
        assert_eq!(bass_label_count(&both.shapes, label), 2, "{label}");
    }
    app.connections.dismiss();
    let home = frame(&ctx, &mut app, vec![]);
    for label in BASS_READS {
        assert_eq!(bass_label_count(&home.shapes, label), 1, "{label}");
    }
    assert!(has_label(&home.shapes, "Read-only device access"));
    assert!(!has_label(&home.shapes, "Connection not verified"));

    let bass = entries(&app)
        .into_iter()
        .find(|(family, _, _)| *family == "variax")
        .expect("simulated Bass connection")
        .2;
    assert_eq!(bass.status(), "Variax Bass 705 · read-only device access");
    assert!(bass.verified_attachment().is_none());
    assert!(
        app.tabs
            .entries
            .iter()
            .any(|entry| entry.title() == "Variax Bass 705 · read-only")
    );

    source.usb(false, false);
    tick(&ctx, &mut app);
    let gone = frame(&ctx, &mut app, vec![]);
    for label in BASS_READS {
        assert!(!has_label(&gone.shapes, label), "{label} after unplugging");
    }
}

#[test]
fn an_unrecognized_guitar_gets_no_bass_reads_on_the_connection_screen() {
    let (ctx, mut app, source) = fixture();
    app.startup_connection = true;
    source.usb(true, false);
    tick(&ctx, &mut app);
    let parent = app.detection.as_ref().unwrap().attachment_key("8-2.1");
    let mut reply = variax_workbench::identity_stage::guitar_reply();
    reply[12..16].copy_from_slice(b"0309");
    let identity = line6_devices::identity::Identity::parse(&reply).unwrap();
    source.finish(
        parent,
        SimulatedGuitar::Unverified(
            variax_workbench::identity_stage::UnverifiedGuitarReply::from_identity(&identity)
                .unwrap(),
        ),
    );
    tick(&ctx, &mut app);
    let view = frame(&ctx, &mut app, vec![]);
    assert!(has_label(&view.shapes, "Unverified firmware"));
    for label in BASS_READS {
        assert!(!has_label(&view.shapes, label), "{label}");
    }
}

#[test]
fn variax_500_read_only_identity_offers_backup_without_granting_editor_control() {
    let (ctx, mut app, source) = fixture();
    source.usb(true, false);
    tick(&ctx, &mut app);
    let parent = entries(&app)[0].2.device.key.attachment.clone();
    let mut reply = variax_workbench::identity_stage::guitar_reply();
    reply[10] = 0;
    let identity = line6_devices::identity::Identity::parse(&reply).unwrap();
    let read_only =
        variax_workbench::identity_stage::UnverifiedGuitarReply::from_identity(&identity).unwrap();
    source.finish(parent, SimulatedGuitar::Unverified(read_only));
    tick(&ctx, &mut app);

    let connected = entries(&app);
    let guitar = connected[1].2;
    assert_eq!(guitar.device.model, "Variax 500");
    assert_eq!(guitar.status(), "Variax 500 · read-only device access");
    assert!(guitar.verified_attachment().is_none());
    assert_eq!(app.verified_backup_guitar(), Some(&guitar.device.key));
    assert!(!app.backup_firmware_blocked(BackupChoice::Variax));
    assert!(!app.backup_firmware_blocked(BackupChoice::VariaxFull));
}

#[test]
fn a_connected_variax_500_is_not_labelled_offline() {
    use variax_workbench::variax_device_sync::Variax500Paths;

    let (ctx, mut app, source) = fixture();
    source.usb(true, false);
    tick(&ctx, &mut app);
    let parent = entries(&app)[0].2.device.key.attachment.clone();
    let mut reply = variax_workbench::identity_stage::guitar_reply();
    reply[10] = 0;
    let identity = line6_devices::identity::Identity::parse(&reply).unwrap();
    source.finish(
        parent,
        SimulatedGuitar::Unverified(
            variax_workbench::identity_stage::UnverifiedGuitarReply::from_identity(&identity)
                .unwrap(),
        ),
    );
    tick(&ctx, &mut app);

    let labels = |app: &Workbench| {
        let (_, id, device) = entries(app).swap_remove(1);
        let entry = &app.tabs.entries[app.tabs.index(id).unwrap()];
        let notice = device.guitar_firmware_notice().unwrap();
        (entry.title(), device.status(), notice.message())
    };
    let paths = |write, sync, bank_names| Variax500Paths {
        write,
        sync,
        bank_names,
    };
    let (title, status, message) = paths(false, false, false).with(|| labels(&app));
    assert_eq!(title, "Variax 500 · read-only");
    assert_eq!(status, "Variax 500 · read-only device access");
    assert!(message.contains("read-only profile"));
    for (open, access) in [
        (paths(true, false, false), "Write to device"),
        (paths(false, true, false), "Sync"),
        (paths(true, true, true), "Write to device, Sync, bank names"),
    ] {
        let (title, status, message) = open.with(|| labels(&app));
        assert_eq!(title, "Variax 500");
        assert_eq!(status, format!("Variax 500/700 · {access}"));
        assert_eq!(
            message,
            format!("Variax 500/700 firmware 3.10 connected: {access}.")
        );
    }

    source.usb(false, false);
    tick(&ctx, &mut app);
    let gone = &entries(&app).into_iter().last().unwrap();
    let entry = &app.tabs.entries[app.tabs.index(gone.1).unwrap()];
    assert_eq!(
        paths(true, true, true).with(|| entry.title()),
        "Variax 500 · disconnected"
    );
}

#[test]
fn unverified_guitar_firmware_warns_on_the_pod_and_opens_an_offline_guitar_tab() {
    let (ctx, mut app, source) = fixture();
    source.usb(true, false);
    tick(&ctx, &mut app);
    assert_eq!(
        entries(&app).len(),
        1,
        "presence alone must not open a guitar tab"
    );
    let attachment = entries(&app)[0].2.device.key.attachment.clone();
    source.finish(attachment.clone(), unverified_guitar(b"0311"));
    tick(&ctx, &mut app);
    let connected = entries(&app);
    assert_eq!(connected.len(), 2);
    let guitar = connected[1].1;
    let offline = connected[1].2;
    let warning = offline.guitar_firmware_notice().unwrap();
    let text = warning.message();
    assert!(text.contains("3.11") && text.contains("3.10"));
    assert!(!text.to_ascii_lowercase().contains("update"));
    assert_eq!(connected[0].2.device.guitar_warning, Some(warning));
    assert!(connected[0].2.guitar_firmware_notice().is_none());
    assert!(offline.verified_attachment().is_none());
    assert!(app.verified_backup_guitar().is_none());
    assert!(app.backup_firmware_blocked(BackupChoice::Variax));
    assert!(!app.backup_firmware_blocked(BackupChoice::Podxt));
    assert!(
        app.tabs.entries[app.tabs.index(guitar).unwrap()]
            .title()
            .ends_with("offline only")
    );
    assert!(has_label(&frame(&ctx, &mut app, vec![]).shapes, &text));

    let input = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/editor-preset.vwm");
    let folder = tempfile::tempdir().unwrap();
    let output = folder.path().join("edited.vwm");
    app.dialogs = Box::new(FakeDialogs {
        save: [Some(output.clone())].into(),
        ..Default::default()
    });
    app.with_tab(guitar, |entry, services| {
        let editor = entry.editor.as_mut() as &mut dyn std::any::Any;
        let editor = editor.downcast_mut::<VariaxEditor>().unwrap();
        editor.load(&input);
        editor.change(|preset| preset.rename("Offline edit"));
        assert!(editor.dirty());
        editor.save_copy(&ctx, services);
    });
    app.poll_picker(&ctx);
    assert_eq!(
        EditorDocument::open(&output).unwrap().preset().name(),
        "Offline edit"
    );
    app.variax_mut()
        .change(|preset| preset.rename("Unsaved edit"));
    assert!(app.variax().dirty());
    assert_eq!(source.0.borrow().completed.len(), 1);

    source.notice(&attachment, SimulatedNotice::Connected);
    source.guitar(attachment);
    tick(&ctx, &mut app);
    let rechecked = entries(&app);
    assert_eq!(rechecked.len(), 2);
    assert!(rechecked[0].2.device.guitar_warning.is_none());
    assert_eq!(rechecked[1].1, guitar);
    assert!(rechecked[1].2.guitar_firmware_notice().is_none());
    assert_eq!(rechecked[1].2.verified_attachment(), Some(("8-2.1", 10)));
    assert!(app.variax().dirty());
    assert_eq!(source.0.borrow().completed.len(), 2);
}

#[test]
fn only_the_attachment_that_reported_unverified_firmware_has_the_notice() {
    let (ctx, mut app, source) = fixture();
    source.usb_paths(&["8-2.1", "8-2.2"], false);
    tick(&ctx, &mut app);
    let detection = app.detection.as_ref().unwrap();
    let first = detection.attachment_key("8-2.1");
    let second = detection.attachment_key("8-2.2");
    source.finish(first, unverified_guitar(b"0309"));
    source.guitar(second);
    tick(&ctx, &mut app);
    tick(&ctx, &mut app);
    assert_eq!(source.0.borrow().completed.len(), 2);
    let connected = entries(&app);
    let (_, unverified_tab, unverified) = connected
        .iter()
        .find(|(family, _, device)| {
            *family == "variax" && device.device.key.attachment.path == "8-2.1"
        })
        .unwrap();
    assert!(unverified.guitar_firmware_notice().is_some());
    assert!(unverified.verified_attachment().is_none());
    let unverified_tab = *unverified_tab;
    let (_, verified_tab, verified) = connected
        .iter()
        .find(|(family, _, device)| {
            *family == "variax" && device.device.key.attachment.path == "8-2.2"
        })
        .unwrap();
    assert!(verified.guitar_firmware_notice().is_none());
    assert_eq!(verified.verified_attachment(), Some(("8-2.2", 10)));
    let verified_tab = *verified_tab;

    source.usb_paths(&["8-2.2"], false);
    tick(&ctx, &mut app);
    let offline = app.tabs.entries[app.tabs.index(unverified_tab).unwrap()]
        .device
        .as_ref()
        .unwrap();
    assert_eq!(offline.connection, Connection::Disconnected);
    assert!(offline.guitar_firmware_notice().is_none());
    assert!(offline.verified_attachment().is_none());
    let still_verified = app.tabs.entries[app.tabs.index(verified_tab).unwrap()]
        .device
        .as_ref()
        .unwrap();
    assert_eq!(still_verified.verified_attachment(), Some(("8-2.2", 10)));

    source.usb_paths(&["8-2.1", "8-2.2"], false);
    tick(&ctx, &mut app);
    let replacement = app.detection.as_ref().unwrap().attachment_key("8-2.1");
    source.guitar(replacement);
    tick(&ctx, &mut app);
    let reattached = app.tabs.entries[app.tabs.index(unverified_tab).unwrap()]
        .device
        .as_ref()
        .unwrap();
    assert!(reattached.guitar_firmware_notice().is_none());
    assert_eq!(reattached.verified_attachment(), Some(("8-2.1", 10)));
}

#[test]
fn a_pod_reply_on_the_guitar_link_cannot_open_an_offline_guitar_tab() {
    let (ctx, mut app, source) = fixture();
    source.usb(true, false);
    tick(&ctx, &mut app);
    let attachment = entries(&app)[0].2.device.key.attachment.clone();
    let reply = variax_workbench::identity_stage::bridge_reply();
    let identity = line6_devices::identity::Identity::parse(&reply).unwrap();
    let assessment =
        variax_workbench::identity_stage::UnverifiedGuitarReply::from_identity(&identity).unwrap();
    source.finish(attachment, SimulatedGuitar::Unverified(assessment));
    tick(&ctx, &mut app);
    assert_eq!(entries(&app).len(), 1);
    assert!(entries(&app)[0].2.device.guitar_warning.is_some());
}

#[test]
fn shell_and_device_check_report_unverified_pod_firmware_and_keep_offline_editing() {
    let (ctx, mut app, source) = fixture();
    source.usb(true, false);
    tick(&ctx, &mut app);
    let key = entries(&app)[0].2.device.key.attachment.clone();
    let mut reply = variax_workbench::identity_stage::bridge_reply();
    reply[15] = 2;
    let identity = line6_devices::identity::Identity::parse(&reply).unwrap();
    let notice = FirmwareNotice::podxt(&identity).unwrap();
    source
        .0
        .borrow_mut()
        .results
        .insert(key, SimulatedOutcome::UnverifiedPod(notice));
    tick(&ctx, &mut app);
    assert_eq!(entries(&app).len(), 1);
    assert!(entries(&app)[0].2.verified_attachment().is_none());
    assert!(app.backup_firmware_blocked(BackupChoice::Podxt));
    assert!(app.backup_firmware_blocked(BackupChoice::Variax));
    let text = notice.message();
    assert!(text.contains("3.02") && text.contains("3.01"));
    assert!(has_label(&frame(&ctx, &mut app, vec![]).shapes, &text));

    app.device_check = Some(ProbeSession::new(RigBackend::Simulated(
        device_probe::SimulatedRig::new(device_probe::Scenario::Connected),
    )));
    app.device_check_open = true;
    frame(&ctx, &mut app, vec![]);
    assert!(app.device_check_visible.contains(&text));
    assert!(!app.device_check_buttons.contains_key("backup-podxt"));
    assert!(!app.device_check_buttons.contains_key("tone-try"));

    let path = tempfile::tempdir().unwrap();
    let tone = path.path().join("offline.l6t");
    std::fs::write(&tone, podxt_panel::tests::sample_pod_tone()).unwrap();
    app.device_check_open = false;
    let tab = app.open_file(tone).unwrap();
    let entry = &app.tabs.entries[app.tabs.index(tab).unwrap()];
    assert_eq!(entry.family.info().id, "podxt");
    assert!(entry.device.is_none());
}

#[test]
fn same_port_replug_hands_the_verified_new_address_to_the_existing_editor() {
    type Attachments = Rc<RefCell<Vec<Option<(String, u8)>>>>;
    struct EditorSpy(Attachments);

    impl FamilyTab for EditorSpy {
        fn show(&mut self, _: &mut egui::Ui, _: &mut EditorServices<'_>) {}
        fn pending_changes(&self) -> tabs::PendingChanges {
            Vec::new()
        }
        fn close_prompt(&mut self, _: &mut egui::Ui, _: &mut EditorServices<'_>) {}
        fn status(&self) -> (&str, Option<&str>) {
            ("", None)
        }
        fn save_copy(&mut self, _: &egui::Context, _: &mut EditorServices<'_>) {}
        fn observe_device(&mut self, device: Option<&DeviceTab>) {
            self.0.borrow_mut().push(
                device
                    .and_then(DeviceTab::verified_attachment)
                    .map(|(path, address)| (path.to_owned(), address)),
            );
        }
    }

    let (ctx, mut app, source) = fixture();
    source.usb(true, false);
    tick(&ctx, &mut app);
    let first = app.detection.as_ref().unwrap().attachment_key("8-2.1");
    source.guitar(first.clone());
    tick(&ctx, &mut app);
    let guitar_id = entries(&app)[1].1;
    let seen = Attachments::default();
    let index = app.tabs.index(guitar_id).unwrap();
    app.tabs.entries[index].editor = Box::new(EditorSpy(seen.clone()));
    tick(&ctx, &mut app);
    assert_eq!(seen.borrow().last(), Some(&Some(("8-2.1".into(), 10))));

    // No absence was observed between the two enumerations.
    source.0.borrow_mut().address = Some(11);
    tick(&ctx, &mut app);
    assert_eq!(seen.borrow().last(), Some(&None));
    let second = app.detection.as_ref().unwrap().attachment_key("8-2.1");
    assert_ne!(first, second);
    source.guitar(second);
    tick(&ctx, &mut app);
    assert_eq!(entries(&app)[1].1, guitar_id);
    assert_eq!(seen.borrow().last(), Some(&Some(("8-2.1".into(), 11))));
}

#[test]
fn full_backup_refuses_a_guitar_replaced_while_the_folder_picker_is_open() {
    let (ctx, mut app, source) = fixture();
    source.usb(true, false);
    tick(&ctx, &mut app);
    let attachment = app.detection.as_ref().unwrap().attachment_key("8-2.1");
    source.guitar(attachment);
    tick(&ctx, &mut app);
    let target = app.verified_backup_guitar().unwrap().clone();

    source.usb(false, false);
    tick(&ctx, &mut app);
    source.usb(true, false);
    tick(&ctx, &mut app);
    let attachment = app.detection.as_ref().unwrap().attachment_key("8-2.1");
    source.guitar(attachment);
    tick(&ctx, &mut app);
    assert_ne!(app.verified_backup_guitar(), Some(&target));
    app.start_backup_in(
        BackupChoice::VariaxFull,
        Some(target),
        Some("unused".into()),
        app.device_check_aux(BackupChoice::VariaxFull, Consent::Yes),
    );
    assert_eq!(
        app.device_check_notice,
        "The verified Variax connection changed. Nothing was sent."
    );
    assert!(app.backup_rx.is_none());
}

#[cfg(feature = "usb")]
#[test]
fn device_check_auxiliary_actions_correlate_consent_picker_wire_and_release() {
    use line6_devices::family::{podxt, variax};
    use line6_devices::session::{
        Link, Path as WirePath, Quiet, Request, RouteClass, Session as WireSession,
        Stage as WireStage, observe_boundary,
    };
    use variax_workbench::podxt_live;
    use variax_workbench::session_log::{SessionLog, Severity};

    struct Permit;
    impl line6_devices::gate::GatePolicy for Permit {
        fn allows(&self, _: line6_devices::gate::Operation) -> bool {
            true
        }
    }

    #[derive(Debug, Default, PartialEq, Eq)]
    struct Transcript {
        sent: Vec<Vec<u8>>,
        waits: Vec<Duration>,
        pauses: Vec<Duration>,
    }

    struct StopOnSend {
        path: WirePath,
        route: RouteClass,
        transcript: Transcript,
        elapsed: Duration,
        release_failed: bool,
    }

    impl Link for StopOnSend {
        fn path(&self) -> WirePath {
            self.path
        }
        fn route_class(&self) -> RouteClass {
            self.route
        }
        fn write(&mut self, bytes: &[u8]) -> Result<(), String> {
            self.transcript.sent.push(bytes.to_vec());
            Err("private device error 330".into())
        }
        fn read(&mut self, wait: Duration) -> Result<Option<Vec<u8>>, String> {
            self.transcript.waits.push(wait);
            self.elapsed += wait;
            Ok(None)
        }
        fn elapsed(&self) -> Duration {
            self.elapsed
        }
        fn pause(&mut self, duration: Duration) {
            self.transcript.pauses.push(duration);
            self.elapsed += duration;
        }
    }

    fn replay(action: DeviceCheckAuxAction, channel: &str) -> Transcript {
        use DeviceCheckAuxAction as Action;
        let (first, path, route) = match action.endpoint() {
            variax_workbench::session_log::Endpoint::Variax => (
                variax::VariaxRequest::Identity.bytes(),
                variax::VariaxRequest::Identity.path(),
                RouteClass::LinuxVariaxViaPodxtUsb,
            ),
            _ => (
                podxt::PodxtRequest::Identity.bytes(),
                podxt::PodxtRequest::Identity.path(),
                RouteClass::LinuxPodxtRawMidi,
            ),
        };
        let mut link = StopOnSend {
            path,
            route,
            transcript: Transcript::default(),
            elapsed: Duration::ZERO,
            release_failed: action == Action::VariaxFullBackup,
        };
        let mut quiet = Quiet;
        let mut session = WireSession::new(&mut link, &Permit, &mut quiet);
        let read = match action {
            Action::VariaxBackup => variax::read_library(&mut session, |_| {}).map(|_| ()),
            Action::VariaxFullBackup => {
                variax::backup::read_full_library_in_session(&mut session, || false, |_| {})
                    .map(|_| ())
            }
            Action::PodxtBackup => {
                assert!(podxt::read_packs(&mut session).is_err());
                podxt::read_library(&mut session, &podxt::BankKind::ALL, |_| {}).map(|_| ())
            }
            Action::TryCurrentTone => {
                podxt_live::live_settings_test(&mut session, &podxt_live::device_check_targets())
                    .map(|_| ())
            }
            Action::PlaySavedTone => {
                let target = podxt_live::parse_channel(channel).unwrap();
                podxt_live::switch_channel(&mut session, target, None, false, |_| {}).map(|_| ())
            }
            Action::WorkbenchHdBackup => unreachable!("HD uses its own synthetic worker"),
        };
        assert!(read.is_err());
        let release = observe_boundary(route, WireStage::Release, || {
            if link.release_failed {
                Err("private release error 330")
            } else {
                Ok(())
            }
        });
        assert_eq!(release.is_err(), link.release_failed);
        let sends = if action == Action::PodxtBackup { 2 } else { 1 };
        assert_eq!(link.transcript.sent, vec![first; sends]);
        link.transcript
    }

    let (ctx, mut app, source) = fixture();
    source.usb(true, false);
    tick(&ctx, &mut app);
    let relay = app.detection.as_ref().unwrap().attachment_key("8-2.1");
    source.guitar(relay);
    tick(&ctx, &mut app);
    assert!(app.verified_backup_guitar().is_some());

    let root = tempfile::tempdir().unwrap();
    let (log, guard) =
        SessionLog::open_lossless_for_test(Some(root.path().join("logs")), Severity::Trace);
    app.session_log_panel.use_log(log.clone());
    app.dialogs = Box::new(FakeDialogs {
        folder: [
            None,
            Some(root.path().join("private backup folder 330")),
            Some(root.path().join("private backup folder 330")),
            Some(root.path().join("private backup folder 330")),
        ]
        .into(),
        ..Default::default()
    });

    app.device_check_aux(BackupChoice::Variax, Consent::No);
    app.start_backup(&ctx, BackupChoice::Variax, true);
    app.poll_picker(&ctx);
    assert!(app.backup_rx.is_none());

    for choice in [
        BackupChoice::Variax,
        BackupChoice::VariaxFull,
        BackupChoice::Podxt,
    ] {
        let baseline = replay(choice.into(), "");
        app.device_check_backup_fixture = Some(Box::new(move |choice, _, _| {
            assert_eq!(replay(choice.into(), ""), baseline);
            Err("private backup result 330".into())
        }));
        app.start_backup(&ctx, choice, true);
        app.poll_picker(&ctx);
        assert!(app.backup_rx.is_some());
        let deadline = Instant::now() + Duration::from_secs(5);
        while app.backup_rx.is_some() {
            assert!(Instant::now() < deadline, "fake backup did not finish");
            frame(&ctx, &mut app, vec![]);
            std::thread::yield_now();
        }
    }
    app.tone_channel = "32D".into();
    for choice in [ToneChoice::Try, ToneChoice::Channel] {
        let baseline = replay(choice.into(), "32D");
        app.device_check_tone_fixture = Some(Box::new(move |choice, channel| {
            assert_eq!(channel, "32D");
            assert_eq!(replay(choice.into(), &channel), baseline);
            Err("private tone result 330".into())
        }));
        app.start_tone(choice);
        assert!(app.tone_rx.is_some());
        let deadline = Instant::now() + Duration::from_secs(5);
        while app.tone_rx.is_some() {
            assert!(Instant::now() < deadline, "fake tone did not finish");
            frame(&ctx, &mut app, vec![]);
            std::thread::yield_now();
        }
    }
    drop(guard);
    let text = fs::read_to_string(log.status().path.unwrap()).unwrap();
    let records: Vec<serde_json::Value> = text
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let aux: Vec<_> = records
        .iter()
        .filter(|r| r["category"] == "device_check_aux")
        .collect();
    assert_eq!(aux[0]["phase"], "consent");
    assert_eq!(aux[0]["choice"], "no");
    assert_eq!(aux[0]["disposition"], "cancelled");
    assert_eq!(aux[3]["phase"], "picker_result");
    assert_eq!(aux[3]["disposition"], "cancelled");
    assert_eq!(aux[1]["operation"], aux[3]["operation"]);

    let mut phases = aux[4..].iter();
    for (action, backup, sends, release) in [
        ("variax_backup", true, 1, "Succeeded"),
        ("variax_full_backup", true, 1, "Failed"),
        ("podxt_backup", true, 2, "Succeeded"),
        ("try_current_tone", false, 1, "Succeeded"),
        ("play_saved_tone", false, 1, "Succeeded"),
    ] {
        let consent = *phases.next().unwrap();
        assert_eq!(consent["phase"], "consent");
        assert_eq!(consent["choice"], "yes");
        assert_eq!(consent["action"], action);
        assert!(consent.get("parent_operation").is_none());
        if backup {
            for (phase, disposition) in [
                ("picker_admission", "queued"),
                ("picker_result", "accepted"),
            ] {
                let picker = phases.next().unwrap();
                assert_eq!(picker["phase"], phase);
                assert_eq!(picker["disposition"], disposition);
                assert_eq!(picker["operation"], consent["operation"]);
            }
        }
        let started = *phases.next().unwrap();
        let done = *phases.next().unwrap();
        assert_eq!(started["phase"], "worker_started");
        assert_eq!(done["phase"], "worker_completed");
        assert_eq!(done["disposition"], "failed");
        assert_eq!(started["parent_operation"], consent["operation"]);
        assert_eq!(done["operation"], started["operation"]);
        assert_eq!(done["action"], action);
        let between = records
            .iter()
            .skip_while(|r| !std::ptr::eq(*r, started))
            .skip(1)
            .take_while(|r| !std::ptr::eq(*r, done))
            .filter(|r| r["operation"] == started["operation"] && r["category"] == "transport")
            .collect::<Vec<_>>();
        assert_eq!(
            between
                .iter()
                .filter(|r| {
                    r["observation"]["stage"] == "Send" && r["observation"]["outcome"] == "Failed"
                })
                .count(),
            sends
        );
        assert_eq!(between.last().unwrap()["observation"]["stage"], "Release");
        assert_eq!(between.last().unwrap()["observation"]["outcome"], release);
        assert!(
            between
                .iter()
                .all(|r| r["parent_operation"] == consent["operation"])
        );
    }
    assert!(phases.next().is_none());
    for private in ["private", "32D", "8-2.1"] {
        assert!(!text.contains(private));
    }
}

#[test]
fn follow_disconnect_keeps_the_tab_and_reattaches_only_after_reconnect_identity() {
    let (ctx, mut app, source) = fixture();
    source.usb(true, false);
    tick(&ctx, &mut app);
    let parent = entries(&app)[0].2.device.key.attachment.clone();
    source.guitar(parent.clone());
    tick(&ctx, &mut app);
    let (_, guitar, device) = entries(&app)[1];
    let old = device.device.key.clone();
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/editor-preset.vwm");
    app.with_tab(guitar, |entry, _| {
        let editor = entry.editor.as_mut() as &mut dyn std::any::Any;
        let editor = editor.downcast_mut::<VariaxEditor>().unwrap();
        editor.load(&file);
        editor.change(|preset| preset.rename("Unsaved model"));
    });

    app.apply_device_event(guitar, tabs::DeviceEvent::GuitarDisconnected(old.clone()));
    assert_eq!(entries(&app)[1].2.connection, Connection::Disconnected);
    assert_eq!(entries(&app)[0].2.connection, Connection::Present);
    assert_eq!(source.0.borrow().completed.len(), 1);

    source.notice(&parent, SimulatedNotice::Connected);
    tick(&ctx, &mut app);
    assert_eq!(entries(&app)[1].2.connection, Connection::Disconnected);
    source.guitar(parent);
    tick(&ctx, &mut app);

    let tabs = entries(&app);
    assert_eq!(tabs.len(), 2);
    assert_eq!(tabs[1].1, guitar);
    assert_eq!(tabs[1].2.connection, Connection::Present);
    assert_ne!(tabs[1].2.device.key, old);
    assert_eq!(
        app.variax().document.as_ref().unwrap().preset().name(),
        "Unsaved model"
    );
}

#[test]
fn follow_notice_for_another_attachment_or_tab_is_ignored() {
    let (ctx, mut app, source) = fixture();
    source.usb(true, false);
    tick(&ctx, &mut app);
    let parent = entries(&app)[0].2.device.key.attachment.clone();
    source.guitar(parent);
    tick(&ctx, &mut app);
    let (_, guitar, device) = entries(&app)[1];
    let old = device.device.key.clone();

    source.usb(false, false);
    tick(&ctx, &mut app);
    source.usb_paths(&["8-4.1"], false);
    tick(&ctx, &mut app);
    let parent = app.detection.as_ref().unwrap().attachment_key("8-4.1");
    source.guitar(parent);
    tick(&ctx, &mut app);
    let pod = entries(&app)[0].1;
    let (_, reattached, device) = entries(&app)[1];
    assert_eq!(reattached, guitar);
    let current = device.device.key.clone();

    app.apply_device_event(guitar, tabs::DeviceEvent::GuitarDisconnected(old));
    app.apply_device_event(pod, tabs::DeviceEvent::GuitarDisconnected(current.clone()));
    assert_eq!(entries(&app)[1].2.connection, Connection::Present);
    assert_eq!(entries(&app)[1].2.device.key, current);
    assert_eq!(source.0.borrow().completed.len(), 2);
}

#[test]
fn unbound_driver_at_start_requires_consent_before_repair_and_identity() {
    use super::super::detection::SimulatedJobKind;

    let (ctx, mut app, source) = fixture();
    source.usb(true, false);
    tick(&ctx, &mut app);
    let parent = entries(&app)[0].2.device.key.attachment.clone();
    source.finish(
        parent.clone(),
        SimulatedGuitar::DriverUnbound("driver unbound".into()),
    );
    tick(&ctx, &mut app);
    assert_eq!(entries(&app).len(), 1);
    assert_eq!(
        entries(&app)[0].2.device.guitar_status.as_deref(),
        Some("Guitar: driver unbound")
    );

    // A passive notice cannot grant consent or send identity on the unbound bridge.
    source.notice(&parent, SimulatedNotice::Connected);
    source.guitar(parent.clone());
    tick(&ctx, &mut app);
    assert_eq!(source.0.borrow().completed.len(), 1);

    detection_button(&ctx, &mut app, "retry-guitar");
    assert!(matches!(
        app.detect_confirmation,
        Some(DetectConfirmation::Reattach { .. })
    ));
    frame(
        &ctx,
        &mut app,
        vec![egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        }],
    );
    assert!(app.detect_confirmation.is_none());
    assert_eq!(source.0.borrow().completed.len(), 1);
    assert_eq!(entries(&app).len(), 1);

    detection_button(&ctx, &mut app, "retry-guitar");
    detection_button(&ctx, &mut app, "yes");
    assert!(app.detect_confirmation.is_none());
    let completed = &source.0.borrow().completed;
    assert_eq!(completed.len(), 2);
    assert_eq!(completed[1].kind, SimulatedJobKind::ReattachGuitarDriver);
    assert_eq!(completed[1].attachment, parent);
    assert_eq!(entries(&app)[1].0, "variax");
}

#[test]
fn driver_repair_consent_does_not_carry_over_to_a_new_usb_address() {
    use super::super::detection::SimulatedJobKind;

    let (ctx, mut app, source) = fixture();
    source.usb(true, false);
    tick(&ctx, &mut app);
    let parent = entries(&app)[0].2.device.key.attachment.clone();
    source.finish(
        parent.clone(),
        SimulatedGuitar::DriverUnbound("driver unbound".into()),
    );
    tick(&ctx, &mut app);
    detection_button(&ctx, &mut app, "retry-guitar");

    source.0.borrow_mut().address = Some(11);
    source.guitar(parent);
    detection_button(&ctx, &mut app, "yes");
    assert_eq!(source.0.borrow().completed.len(), 1);
    let replacement = app.detection.as_ref().unwrap().attachment_key("8-2.1");
    source.finish(
        replacement,
        SimulatedGuitar::DriverUnbound("replacement driver unbound".into()),
    );
    tick(&ctx, &mut app);
    assert_eq!(entries(&app).len(), 1);
    assert_eq!(
        source.0.borrow().completed[1].kind,
        SimulatedJobKind::Initial
    );
}

#[test]
fn mac_discovery_retries_at_cadence_until_the_two_identities_verify() {
    let (_, mut app, source) = fixture();
    source.usb(true, false);
    source.0.borrow_mut().registry_id = Some(30);
    let service = app.detection.as_mut().unwrap();
    let start = Instant::now();
    let profiles = registry::DEVICE_PROFILES;
    service
        .refresh_at(Scan::Confirmed, profiles, start)
        .unwrap();
    let key = service.attachment_key("8-2.1");
    source
        .0
        .borrow_mut()
        .results
        .insert(key.clone(), SimulatedOutcome::MacPodSilent);

    service
        .refresh_at(Scan::Automatic, profiles, start)
        .unwrap();
    source.finish(key.clone(), SimulatedGuitar::Silent);
    service
        .refresh_at(
            Scan::Automatic,
            profiles,
            start + Duration::from_millis(499),
        )
        .unwrap();
    assert_eq!(source.0.borrow().completed.len(), 1);
    let first_retry = start + Duration::from_millis(500);
    service
        .refresh_at(Scan::Automatic, profiles, first_retry)
        .unwrap();

    source.guitar(key.clone());
    let guitar_retry = first_retry + Duration::from_millis(500);
    source.0.borrow_mut().interfaces_unavailable = true;
    service
        .refresh_at(Scan::Automatic, profiles, guitar_retry)
        .unwrap();
    assert_eq!(source.0.borrow().completed.len(), 2);
    source.0.borrow_mut().interfaces_unavailable = false;
    let devices = service
        .refresh_at(
            Scan::Automatic,
            profiles,
            guitar_retry + Duration::from_millis(500),
        )
        .unwrap();
    let guitar_key = devices
        .iter()
        .find(|device| device.support == DeviceSupport::Verified("3.10"))
        .unwrap()
        .key
        .clone();

    source.guitar(key.clone());
    service
        .refresh_at(
            Scan::Automatic,
            profiles,
            guitar_retry + Duration::from_secs(20),
        )
        .unwrap();
    let kinds: Vec<_> = source
        .0
        .borrow()
        .completed
        .iter()
        .map(|job| job.kind)
        .collect();
    assert_eq!(
        kinds,
        [
            super::super::detection::SimulatedJobKind::Initial,
            super::super::detection::SimulatedJobKind::Initial,
            super::super::detection::SimulatedJobKind::DiscoverGuitar,
        ]
    );

    // Interface publication can temporarily disappear on a still-present USB
    // attachment. It withdraws the tab's connection without rearming identity.
    source.0.borrow_mut().interfaces_unavailable = true;
    let devices = service
        .refresh_at(
            Scan::Automatic,
            profiles,
            guitar_retry + Duration::from_secs(21),
        )
        .unwrap();
    assert_eq!(devices.len(), 2);
    assert!(devices.iter().any(|device| device.key == guitar_key));
    assert!(
        devices
            .iter()
            .all(|device| device.support == DeviceSupport::PresenceUncertain)
    );
    source.0.borrow_mut().interfaces_unavailable = false;
    let devices = service
        .refresh_at(
            Scan::Automatic,
            profiles,
            guitar_retry + Duration::from_secs(22),
        )
        .unwrap();
    assert!(devices.iter().any(
        |device| device.key == guitar_key && device.support == DeviceSupport::Verified("3.10")
    ));
    assert_eq!(source.0.borrow().completed.len(), 3);

    service
        .report_guitar_disconnect(&guitar_key, profiles)
        .unwrap();
    service
        .refresh_at(
            Scan::Automatic,
            profiles,
            guitar_retry + Duration::from_secs(23),
        )
        .unwrap();
    assert_eq!(
        source.0.borrow().completed.last().unwrap().kind,
        super::super::detection::SimulatedJobKind::DiscoverGuitar
    );
    assert_eq!(source.0.borrow().completed.len(), 4);
}

#[test]
fn mac_discovery_defers_for_a_busy_rig_and_stops_on_failed_cleanup() {
    for busy in [
        SimulatedOutcome::Deferred,
        SimulatedOutcome::OtherProcessBusy,
    ] {
        let (_, mut app, source) = fixture();
        source.usb(true, false);
        source.0.borrow_mut().registry_id = Some(30);
        let service = app.detection.as_mut().unwrap();
        let start = Instant::now();
        let profiles = registry::DEVICE_PROFILES;
        service
            .refresh_at(Scan::Confirmed, profiles, start)
            .unwrap();
        let key = service.attachment_key("8-2.1");
        source.0.borrow_mut().results.insert(key.clone(), busy);
        service
            .refresh_at(Scan::Automatic, profiles, start)
            .unwrap();
        source.finish(key.clone(), SimulatedGuitar::CleanupFailed);
        service
            .refresh_at(
                Scan::Automatic,
                profiles,
                start + Duration::from_millis(499),
            )
            .unwrap();
        assert_eq!(source.0.borrow().completed.len(), 1);
        service
            .refresh_at(
                Scan::Automatic,
                profiles,
                start + Duration::from_millis(500),
            )
            .unwrap();
        source.guitar(key);
        source.0.borrow_mut().interfaces_unavailable = true;
        service
            .refresh_at(Scan::Automatic, profiles, start + Duration::from_secs(1))
            .unwrap();
        source.0.borrow_mut().interfaces_unavailable = false;
        service
            .refresh_at(Scan::Automatic, profiles, start + Duration::from_secs(2))
            .unwrap();
        assert_eq!(source.0.borrow().completed.len(), 2);

        source.0.borrow_mut().registry_id = Some(31);
        service
            .refresh_at(Scan::Confirmed, profiles, start + Duration::from_secs(3))
            .unwrap();
        source.guitar(service.attachment_key("8-2.1"));
        let devices = service
            .refresh_at(Scan::Automatic, profiles, start + Duration::from_secs(3))
            .unwrap();
        assert_eq!(source.0.borrow().completed.len(), 3);
        assert!(
            devices
                .iter()
                .any(|device| device.support == DeviceSupport::Verified("3.10"))
        );
    }
}

#[test]
fn mac_identity_diagnostics_keep_current_usb_and_historical_guitar_distinct() {
    let (_, mut app, source) = fixture();
    source.usb(true, false);
    source.0.borrow_mut().registry_id = Some(30);
    let service = app.detection.as_mut().unwrap();
    let now = Instant::now();
    let profiles = registry::DEVICE_PROFILES;
    service.refresh_at(Scan::Confirmed, profiles, now).unwrap();
    let key = service.attachment_key("8-2.1");
    source.guitar(key.clone());
    service.refresh_at(Scan::Automatic, profiles, now).unwrap();

    assert!(service.queue_guitar_refresh(&key, false));
    source.finish(key.clone(), SimulatedGuitar::Silent);
    let devices = service
        .refresh_at(Scan::Automatic, profiles, now + Duration::from_secs(1))
        .unwrap();
    let [pod, guitar] = devices.as_slice() else {
        panic!("the waiting guitar remains alongside the PODxt")
    };
    assert_eq!(guitar.support, DeviceSupport::PresenceUncertain);
    assert_eq!(pod.support, DeviceSupport::Verified("3.01"));
    let status = pod.guitar_status.as_deref().unwrap();
    assert!(status.contains("Guitar identity reply missing or incomplete; checking again."));
    assert!(status.contains("last verified Variax 600 3.10"));
    let details = pod.mac_identity_details.as_deref().unwrap();
    assert!(details.contains("path 8-2.1"));
    assert!(details.contains("USB interfaces 0 and 1"));
    assert!(details.contains("USB configuration unknown"));

    assert!(service.queue_guitar_refresh(&key, false));
    source
        .0
        .borrow_mut()
        .results
        .insert(key, SimulatedOutcome::OtherProcessBusy);
    let devices = service
        .refresh_at(Scan::Automatic, profiles, now + Duration::from_secs(2))
        .unwrap();
    let status = devices[0].guitar_status.as_deref().unwrap();
    assert!(status.contains("busy with another operation"));
    assert!(status.contains("last verified Variax 600 3.10"));
}

#[test]
fn mac_discovery_stops_on_unverified_identity_or_receive_error() {
    use line6_devices::identity::Identity;
    use variax_workbench::{firmware_notice::FirmwareNotice, identity_stage::bridge_reply};

    let mut wrong_firmware = bridge_reply();
    wrong_firmware[15] = 2;
    let identity = Identity::parse(&wrong_firmware).unwrap();
    for terminal in [
        SimulatedOutcome::UnverifiedPod(FirmwareNotice::podxt(&identity).unwrap()),
        SimulatedOutcome::Finished {
            pod_firmware: Some("3.01"),
            guitar: SimulatedGuitar::Unavailable(
                "The guitar sent data without a valid identity.".into(),
            ),
        },
    ] {
        let (_, mut app, source) = fixture();
        source.usb(true, false);
        source.0.borrow_mut().registry_id = Some(30);
        let service = app.detection.as_mut().unwrap();
        let start = Instant::now();
        let profiles = registry::DEVICE_PROFILES;
        service
            .refresh_at(Scan::Confirmed, profiles, start)
            .unwrap();
        let key = service.attachment_key("8-2.1");
        source.0.borrow_mut().results.insert(key.clone(), terminal);
        service
            .refresh_at(Scan::Automatic, profiles, start)
            .unwrap();
        source.guitar(key);
        service
            .refresh_at(Scan::Automatic, profiles, start + Duration::from_secs(10))
            .unwrap();
        assert_eq!(source.0.borrow().completed.len(), 1);
    }
}

#[test]
fn connection_window_distinguishes_unavailable_failed_and_empty_inventory() {
    let (ctx, mut app, source) = fixture();
    let detection = app.detection.take();
    app.new_tab(registry::LEGACY_STARTUP);
    let editor = app.tabs.active;
    frame(&ctx, &mut app, vec![]);
    let editing = frame(&ctx, &mut app, vec![]);
    assert!(!has_label(&editing.shapes, "Device detection unavailable"));
    assert_eq!(app.tabs.active, editor);

    app.tabs.active = None;
    frame(&ctx, &mut app, vec![]);
    let offline = frame(&ctx, &mut app, vec![]);
    assert!(has_label(&offline.shapes, "Device detection unavailable"));
    assert!(has_label(&offline.shapes, "Edit offline"));
    assert!(!has_label(
        &offline.shapes,
        "No supported device is connected"
    ));
    assert_eq!(source.0.borrow().reads, 0);

    app.detection = detection;
    source.0.borrow_mut().fail = true;
    tick(&ctx, &mut app);
    let failed = frame(&ctx, &mut app, vec![]);
    assert!(has_label(&failed.shapes, "Device check failed"));
    assert!(has_label(
        &failed.shapes,
        "could not read injected USB metadata"
    ));
    assert!(!has_label(
        &failed.shapes,
        "No supported device is connected"
    ));

    source.0.borrow_mut().fail = false;
    tick(&ctx, &mut app);
    let empty = frame(&ctx, &mut app, vec![]);
    assert!(has_label(&empty.shapes, "No supported device is connected"));
    assert!(!has_label(&empty.shapes, "Device check failed"));
    assert!(app.tabs.active.is_none());
    assert!(entries(&app).is_empty());
}

#[test]
fn failed_inventory_retry_requests_one_scan_on_startup_and_home() {
    use super::super::shell_tests::session_log::shell_records;
    use variax_workbench::session_log::{SessionLog, Severity};

    for startup in [true, false] {
        let (ctx, mut app, source) = fixture();
        let root = tempfile::tempdir().unwrap();
        let (log, guard) =
            SessionLog::open_lossless_for_test(Some(root.path().join("logs")), Severity::Trace);
        app.session_log_panel.use_log(log.clone());
        app.startup_connection = startup;
        source.0.borrow_mut().fail = true;
        tick(&ctx, &mut app);
        let failed = frame(&ctx, &mut app, vec![]);
        assert!(has_label(&failed.shapes, "Device check failed"));
        assert!(visible_label_position(&failed, "Retry").is_some());
        let reads = source.0.borrow().reads;

        click_sync_label(&ctx, &mut app, "Retry");
        let failed_again = frame(&ctx, &mut app, vec![]);
        assert!(has_label(&failed_again.shapes, "Device check failed"));
        assert!(visible_label_position(&failed_again, "Retry").is_some());
        assert_eq!(source.0.borrow().reads, reads + 1);

        source.0.borrow_mut().fail = false;
        click_sync_label(&ctx, &mut app, "Retry");
        let empty = frame(&ctx, &mut app, vec![]);
        assert!(has_label(&empty.shapes, "No device connected"));
        assert!(!has_label(&empty.shapes, "Device check failed"));
        assert!(!has_label(&empty.shapes, "Retry"));
        assert_eq!(source.0.borrow().reads, reads + 2);
        assert_eq!(app.startup_connection, startup);
        assert!(source.0.borrow().completed.is_empty());

        app.detection = None;
        app.connections.detection(connections::Detection::Idle);
        let unavailable = frame(&ctx, &mut app, vec![]);
        assert!(has_label(
            &unavailable.shapes,
            "Device detection unavailable"
        ));
        assert!(!has_label(&unavailable.shapes, "Retry"));

        drop(guard);
        let text = fs::read_to_string(log.status().path.unwrap()).unwrap();
        let records = shell_records(&text);
        assert_eq!(records.len(), 2);
        for record in records {
            assert_eq!(record["action"]["id"], "detect_devices");
            assert_eq!(record["action"]["input"], "button");
            assert_eq!(record["endpoint"], "workbench");
            assert_eq!(record["disposition"], "queued");
        }
        assert!(!text.contains("injected USB metadata"));
        assert!(!text.contains("\"category\":\"transport\""));
    }
}

#[test]
fn connection_window_updates_after_startup_and_keeps_the_open_editor() {
    let (ctx, mut app, source) = fixture();
    app.new_tab(registry::LEGACY_STARTUP);
    let editor = app.tabs.active.unwrap();
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/editor-preset.vwm");
    app.with_tab(editor, |entry, _| {
        let editor = entry.editor.as_mut() as &mut dyn std::any::Any;
        let editor = editor.downcast_mut::<VariaxEditor>().unwrap();
        editor.load(&file);
        editor.change(|preset| preset.rename("Unsaved model"));
    });
    app.tabs.active = None;
    tick(&ctx, &mut app);
    let empty = frame(&ctx, &mut app, vec![]);
    assert!(has_label(&empty.shapes, "No supported device is connected"));

    source.usb(true, true);
    tick(&ctx, &mut app);
    let waiting = frame(&ctx, &mut app, vec![]);
    assert!(has_label(&waiting.shapes, "PODxt Live"));
    assert!(has_label(&waiting.shapes, "Checking connection…"));
    assert!(!has_label(&waiting.shapes, "POD HD500X Connected"));
    assert!(!has_label(
        &waiting.shapes,
        "No supported device is connected"
    ));
    assert_eq!(
        entries(&app).len(),
        1,
        "passive inventory may not open the HD editor"
    );
    assert!(app.tabs.active.is_none(), "Home stays selected");

    app.tabs.active = Some(editor);
    let relay = entries(&app)[0].2.device.key.attachment.clone();
    source.guitar(relay);
    tick(&ctx, &mut app);
    let verified = frame(&ctx, &mut app, vec![]);
    assert!(has_label(&verified.shapes, "PODxt Live Connected"));
    assert!(has_label(&verified.shapes, "Variax 300/600 Connected"));
    #[cfg(feature = "usb")]
    assert!(has_label(
        &verified.shapes,
        variax_workbench::PODXT_LIBRARY_DOWNLOAD_UNAVAILABLE
    ));
    #[cfg(not(feature = "usb"))]
    assert!(has_label(
        &verified.shapes,
        "Library download is unavailable for this connection."
    ));
    assert_eq!(source.0.borrow().completed.len(), 1);
    assert_eq!(app.tabs.active, Some(editor));
    assert_eq!(
        app.variax().document.as_ref().unwrap().preset().name(),
        "Unsaved model"
    );
}

#[test]
fn connection_window_scopes_disconnect_and_reconnect_to_the_current_generation() {
    let (ctx, mut app, source) = fixture();
    source.usb(true, true);
    tick(&ctx, &mut app);
    let relay = entries(&app)[0].2.device.key.attachment.clone();
    source.guitar(relay.clone());
    tick(&ctx, &mut app);
    let (_, guitar, device) = entries(&app)[1];
    let old_guitar = device.device.key.clone();
    let active = app.tabs.active;
    assert!(active.is_some());

    app.apply_device_event(
        guitar,
        tabs::DeviceEvent::GuitarDisconnected(old_guitar.clone()),
    );
    let guitar_lost = frame(&ctx, &mut app, vec![]);
    assert!(has_label(&guitar_lost.shapes, "Disconnected"));
    assert!(!has_label(&guitar_lost.shapes, "Variax 300/600 Connected"));
    assert!(has_label(&guitar_lost.shapes, "PODxt Live Connected"));
    assert!(!has_label(&guitar_lost.shapes, "POD HD500X Connected"));

    source.notice(&relay, SimulatedNotice::Connected);
    tick(&ctx, &mut app);
    source.guitar(relay);
    tick(&ctx, &mut app);
    let returned_guitar = entries(&app)[1].2.device.key.clone();
    assert_ne!(returned_guitar, old_guitar);

    source.0.borrow_mut().fail = true;
    tick(&ctx, &mut app);
    let failed = frame(&ctx, &mut app, vec![]);
    assert!(has_label(&failed.shapes, "Device check failed"));
    assert!(!has_label(&failed.shapes, "PODxt Live Connected"));
    assert!(has_label(
        &failed.shapes,
        "Connection temporarily unverified"
    ));

    source.0.borrow_mut().fail = false;
    source.usb(false, true);
    tick(&ctx, &mut app);
    let relay_lost = frame(&ctx, &mut app, vec![]);
    assert!(!has_label(&relay_lost.shapes, "PODxt Live Connected"));
    assert!(!has_label(&relay_lost.shapes, "Variax 300/600 Connected"));
    assert_eq!(entries(&app)[1].2.connection, Connection::Disconnected);
    assert!(!has_label(&relay_lost.shapes, "POD HD500X Connected"));

    source.usb(true, true);
    tick(&ctx, &mut app);
    let new_relay = app.detection.as_ref().unwrap().attachment_key("8-2.1");
    assert_ne!(new_relay, old_guitar.attachment);
    source.guitar(new_relay);
    tick(&ctx, &mut app);
    app.apply_device_event(
        guitar,
        tabs::DeviceEvent::GuitarDisconnected(returned_guitar),
    );
    let returned = frame(&ctx, &mut app, vec![]);
    assert!(!has_label(&returned.shapes, "Reconnected after disconnect"));
    assert!(has_label(&returned.shapes, "Variax 300/600 Connected"));
    assert!(!has_label(&returned.shapes, "Disconnected"));
    assert_eq!(entries(&app)[1].1, guitar);
    assert_eq!(app.tabs.active, active);
}

#[test]
fn startup_groups_live_families_as_they_arrive_verify_and_disconnect() {
    let (ctx, mut app, source) = fixture();
    app.startup_connection = true;
    source.usb(false, true);
    tick(&ctx, &mut app);

    let y = |view: &egui::FullOutput, label| visible_label_position(view, label).unwrap().y;
    let empty = frame(&ctx, &mut app, vec![]);
    assert!(y(&empty, "Connecting") < y(&empty, "No device connected"));
    assert!(y(&empty, "No device connected") < y(&empty, "Supported"));
    assert!(y(&empty, "Supported") < y(&empty, "PODxt Live"));
    assert!(y(&empty, "PODxt Live") < y(&empty, "Variax 300/600"));
    assert!(!has_label(&empty.shapes, "POD HD500X Connected"));
    assert!(!has_label(&empty.shapes, "Device check failed"));
    assert!(has_label(&empty.shapes, "Edit offline"));
    assert!(entries(&app).is_empty());
    assert!(source.0.borrow().completed.is_empty());

    source.usb(true, true);
    tick(&ctx, &mut app);
    let relay = app.detection.as_ref().unwrap().attachment_key("8-2.1");
    let pending = frame(&ctx, &mut app, vec![]);
    assert!(y(&pending, "Connecting") < y(&pending, "PODxt Live"));
    assert!(y(&pending, "Checking connection…") < y(&pending, "Supported"));
    assert!(y(&pending, "Supported") < y(&pending, "Variax 300/600"));

    source.finish(relay, SimulatedGuitar::Verified("3.10"));
    tick(&ctx, &mut app);
    let paired = frame(&ctx, &mut app, vec![]);
    assert!(y(&paired, "Connecting") < y(&paired, "PODxt Live Connected"));
    assert!(y(&paired, "PODxt Live Connected") < y(&paired, "Variax 300/600 Connected"));
    assert!(y(&paired, "Variax 300/600 Connected") < y(&paired, "Supported"));
    assert!(!has_label(&paired.shapes, "PODxt Live"));
    assert!(!has_label(&paired.shapes, "Variax 300/600"));

    source.usb(false, true);
    tick(&ctx, &mut app);
    let detached = frame(&ctx, &mut app, vec![]);
    assert!(y(&detached, "No device connected") < y(&detached, "Supported"));
    assert!(y(&detached, "Supported") < y(&detached, "PODxt Live"));
    assert!(y(&detached, "Supported") < y(&detached, "Variax 300/600"));
    assert!(has_label(&detached.shapes, "Disconnected"));
    assert!(app.startup_connection);
}

#[derive(Default)]
struct FakeSync {
    starts: usize,
    cancellations: usize,
    gain: u8,
    update: Option<tabs::SyncUpdate>,
    complete_library: bool,
    #[cfg(feature = "usb")]
    reconnect_complete: bool,
    busy: bool,
    close_blocked: bool,
    shared_presentation: bool,
    sync_pending: bool,
    local_read: bool,
    local_cleanup_failed: bool,
    close_calls: usize,
}

struct SyncEditor {
    state: Rc<RefCell<FakeSync>>,
    total: std::num::NonZeroUsize,
    consent: bool,
}

impl FamilyTab for SyncEditor {
    #[cfg(feature = "usb")]
    fn reconnect_pending(&self) -> bool {
        self.state.borrow().reconnect_complete
    }

    #[cfg(feature = "usb")]
    fn poll_same_guitar_reconnect(
        &mut self,
        _: &egui::Context,
        _: &variax_workbench::session_log::Operation,
    ) -> tabs::ReconnectProgress {
        self.state.borrow_mut().reconnect_complete = false;
        tabs::ReconnectProgress::Complete
    }

    fn local_sync_phase(&self) -> Option<super::sync_presentation::Phase> {
        self.state
            .borrow()
            .local_read
            .then_some(super::sync_presentation::Phase::Reading { done: 1, total: 10 })
    }

    fn cancel_local_sync(&mut self) {
        self.state.borrow_mut().cancellations += 1;
    }

    fn local_sync_cleanup_failed(&self) -> bool {
        self.state.borrow().local_cleanup_failed
    }

    fn observe_sync_pending(&mut self, pending: bool) {
        self.state.borrow_mut().sync_pending = pending;
    }
    fn sync_library_empty(&self) -> bool {
        let state = self.state.borrow();
        state.shared_presentation && !state.complete_library && state.gain == 0
    }
    fn sync_labels(&self) -> Option<tabs::SyncLabels> {
        self.state
            .borrow()
            .shared_presentation
            .then_some(if self.consent {
                tabs::SyncLabels {
                    resource: "guitar",
                    library: "guitar library",
                    cancel: "Cancel guitar read",
                }
            } else {
                tabs::SyncLabels {
                    resource: "PODxt Live",
                    library: "library",
                    cancel: "Cancel library read",
                }
            })
    }

    fn show_file_during_sync(&self) -> bool {
        self.state.borrow().gain != 0
    }
    fn begin_close(&mut self) {
        let mut state = self.state.borrow_mut();
        state.close_calls += 1;
        if state.starts > 0 && !state.complete_library && state.cancellations == 0 {
            state.cancellations += 1;
        }
    }

    fn poll_close(&mut self) -> std::task::Poll<tabs::CloseRelease> {
        if self.state.borrow().close_blocked {
            std::task::Poll::Pending
        } else {
            std::task::Poll::Ready(tabs::CloseRelease::Checked(Ok(())))
        }
    }

    fn show(&mut self, ui: &mut egui::Ui, _: &mut EditorServices<'_>) {
        let mut state = self.state.borrow_mut();
        if state.shared_presentation && !state.complete_library && state.gain == 0 {
            ui.label("No Variax library is available");
            ui.label("Follow paused while the rig is in use.");
        }
        if state.shared_presentation && !state.sync_pending {
            ui.label("Download from guitar…");
        }
        if ui.button("Increase test gain").clicked() {
            state.gain += 1;
        }
        ui.label(format!("Test gain {}", state.gain));
    }
    fn pending_changes(&self) -> tabs::PendingChanges {
        (self.state.borrow().gain != 0)
            .then(|| "Test gain".into())
            .into_iter()
            .collect()
    }
    fn close_prompt(&mut self, ui: &mut egui::Ui, services: &mut EditorServices<'_>) {
        ui.scope(|ui| {
            if ui.button("Keep test edits").clicked() {
                services.close = CloseResult::Cancelled;
            }
        });
    }
    fn status(&self) -> (&str, Option<&str>) {
        if self.state.borrow().shared_presentation {
            ("Reconnecting…", None)
        } else {
            ("", None)
        }
    }
    fn save_copy(&mut self, _: &egui::Context, _: &mut EditorServices<'_>) {}

    fn busy(&self) -> bool {
        self.state.borrow().busy
    }

    fn connection_sync_admission(&self, consent: bool) -> tabs::SyncAdmission {
        if self.busy() {
            tabs::SyncAdmission::Busy
        } else if self.consent && !consent {
            tabs::SyncAdmission::Consent("Temporarily switch presets?")
        } else {
            tabs::SyncAdmission::Ready(self.total)
        }
    }

    fn start_connection_sync(
        &mut self,
        _: &egui::Context,
        _: &variax_workbench::session_log::Operation,
    ) -> Result<(), String> {
        let mut state = self.state.borrow_mut();
        state.starts += 1;
        state.update = Some(tabs::SyncUpdate::WaitingForRig);
        Ok(())
    }

    fn connection_sync_update(&mut self) -> Option<tabs::SyncUpdate> {
        let mut state = self.state.borrow_mut();
        match state.update {
            Some(tabs::SyncUpdate::Reading(count)) => Some(tabs::SyncUpdate::Reading(count)),
            Some(tabs::SyncUpdate::WaitingForRig) => Some(tabs::SyncUpdate::WaitingForRig),
            _ => {
                let update = state.update.take();
                state.complete_library |=
                    matches!(update, Some(tabs::SyncUpdate::Finished(Ok(()))));
                update
            }
        }
    }

    fn has_session_library(&self) -> bool {
        self.state.borrow().complete_library
    }

    fn cancel_connection_sync(&mut self) {
        self.state.borrow_mut().cancellations += 1;
    }
}

#[cfg(feature = "usb")]
#[test]
fn paired_startup_defers_the_variax_sweep_and_follow_until_pod_checked_release() {
    use tabs::SyncUpdate::{Finished, Reading};
    use variax_workbench::session_log::{SessionLog, Severity};

    let (ctx, mut app, source) = fixture();
    let folder = tempfile::tempdir().unwrap();
    let (log, guard) =
        SessionLog::open_lossless_for_test(Some(folder.path().into()), Severity::Trace);
    app.session_log_panel.use_log(log.clone());
    app.startup_connection = true;
    source.usb(true, false);
    tick(&ctx, &mut app);
    let relay = app.detection.as_ref().unwrap().attachment_key("8-2.1");
    source.guitar(relay);
    app.next_detection = Instant::now();
    app.poll_detection(&ctx);
    let pod = Rc::new(RefCell::new(FakeSync {
        busy: true,
        ..Default::default()
    }));
    let guitar = Rc::new(RefCell::new(FakeSync::default()));
    for (entry, (state, count)) in app
        .tabs
        .entries
        .iter_mut()
        .zip([(&pod, 128), (&guitar, 60)])
    {
        entry.editor = Box::new(SyncEditor {
            state: state.clone(),
            total: count.try_into().unwrap(),
            consent: true,
        });
    }
    let deferred = |app: &Workbench| entries(app)[1].2.defer_variax_follow;

    // The POD initial tone holds the rig before Model Sync can start.
    let connecting = frame(&ctx, &mut app, vec![]);
    assert_eq!(guitar.borrow().starts, 0);
    assert_eq!(pod.borrow().starts, 0);
    assert!(has_label(
        &connecting.shapes,
        "Waiting to sync · the PODxt Live connection"
    ));
    assert!(!has_label(&connecting.shapes, "Sync failed"));
    assert!(deferred(&app));

    pod.borrow_mut().busy = false;
    frame(&ctx, &mut app, vec![]);
    assert_eq!(pod.borrow().starts, 1);
    pod.borrow_mut().update = Some(Reading(128));
    let downloading = frame(&ctx, &mut app, vec![]);
    assert!(!has_label(&downloading.shapes, "Sync failed"));
    assert_eq!(
        guitar.borrow().starts,
        0,
        "last slot is not checked release"
    );
    assert!(deferred(&app));

    pod.borrow_mut().update = Some(Finished(Ok(())));
    frame(&ctx, &mut app, vec![]);
    frame(&ctx, &mut app, vec![]);
    assert_eq!(guitar.borrow().starts, 1);
    assert!(deferred(&app));

    guitar.borrow_mut().update = Some(Finished(Ok(())));
    frame(&ctx, &mut app, vec![]);
    frame(&ctx, &mut app, vec![]);
    assert!(!deferred(&app));

    drop(guard);
    let records = connection_records(&fs::read_to_string(log.status().path.unwrap()).unwrap());
    let locate = |endpoint, stage, outcome| {
        records
            .iter()
            .position(|record| {
                record["endpoint"] == endpoint
                    && record["stage"] == stage
                    && record["outcome"] == outcome
            })
            .expect("expected connection record")
    };
    let waiting = locate("variax", "preflight", "busy");
    let pod_finished = locate("podxt", "sweep", "fresh_library");
    let guitar_started = locate("variax", "sweep", "started");
    assert!(waiting < pod_finished && pod_finished < guitar_started);
    assert_eq!(records[waiting]["reason"], "route_busy");
    assert_eq!(
        records[guitar_started]["route"],
        "linux_variax_via_podxt_usb"
    );
    assert_eq!(
        records[waiting]["operation"],
        records[guitar_started]["operation"]
    );
    assert!(!records.iter().any(|record| {
        ["failed", "cancelled"]
            .iter()
            .any(|outcome| record["outcome"] == *outcome)
    }));
}

#[test]
fn guitar_first_verification_waits_for_podxt_on_mac_and_linux_routes() {
    use tabs::SyncUpdate::{Finished, Reading};

    for (registry_id, startup) in [
        (Some(30), true),
        (Some(30), false),
        (None, true),
        (None, false),
    ] {
        let (ctx, mut app, source) = fixture();
        app.startup_connection = startup;
        source.0.borrow_mut().registry_id = registry_id;
        source.usb(true, false);
        app.poll_detection(&ctx);
        let relay = app.detection.as_ref().unwrap().attachment_key("8-2.1");
        source.guitar(relay);
        app.next_detection = Instant::now();
        app.poll_detection(&ctx);

        let mut devices: Vec<_> = entries(&app)
            .into_iter()
            .map(|(_, _, tab)| tab.device.clone())
            .collect();
        assert_eq!(devices.len(), 2);
        let pod_index = devices
            .iter()
            .position(|device| device.key.family_id == "podxt")
            .unwrap();
        let pod_verified = devices[pod_index].support.clone();
        assert_eq!(pod_verified, DeviceSupport::Verified("3.01"));
        devices[pod_index].support = DeviceSupport::IdentityPending;
        let publish = |app: &mut Workbench, devices: Vec<_>| {
            app.reconcile_connection_inventory(&devices);
            app.tabs
                .reconcile_devices(devices, registry::FAMILIES, &app.defaults)
                .unwrap();
        };

        let pod = Rc::new(RefCell::new(FakeSync::default()));
        let guitar = Rc::new(RefCell::new(FakeSync::default()));
        for entry in &mut app.tabs.entries {
            let (state, total) = match entry.family.info().id {
                "podxt" => (&pod, 128),
                "variax" => (&guitar, 60),
                _ => unreachable!(),
            };
            entry.editor = Box::new(SyncEditor {
                state: state.clone(),
                total: total.try_into().unwrap(),
                consent: false,
            });
        }
        // Feed the scheduler the guitar's verified report while the PODxt
        // report is still pending. Keep the fake detector between scans.
        publish(&mut app, devices.clone());
        app.next_detection = Instant::now() + Duration::from_secs(60);
        app.tabs.active = None;
        let waiting = frame(&ctx, &mut app, vec![]);
        assert!(has_label(
            &waiting.shapes,
            "Waiting to sync · the PODxt Live connection"
        ));
        assert_eq!(pod.borrow().starts, 0);
        assert_eq!(guitar.borrow().starts, 0);

        devices[pod_index].support = pod_verified;
        publish(&mut app, devices);
        frame(&ctx, &mut app, vec![]);
        assert_eq!(pod.borrow().starts, 1);
        assert_eq!(guitar.borrow().starts, 0);

        pod.borrow_mut().update = Some(Reading(128));
        let reading = frame(&ctx, &mut app, vec![]);
        assert!(has_label(&reading.shapes, "Model Sync 128 of 128"));
        assert!(has_label(
            &reading.shapes,
            "Waiting to sync · the PODxt Live connection"
        ));
        assert_eq!(guitar.borrow().starts, 0);

        pod.borrow_mut().update = Some(Finished(Ok(())));
        frame(&ctx, &mut app, vec![]);
        frame(&ctx, &mut app, vec![]);
        assert_eq!(pod.borrow().starts, 1);
        assert_eq!(guitar.borrow().starts, 1);
    }
}

#[test]
fn startup_sync_queues_the_guitar_until_checked_release_while_independent_work_continues() {
    use tabs::SyncUpdate::{Finished, Reading, WaitingForRig};

    let (ctx, mut app, source) = fixture();
    source.usb_paths(&["8-2.1", "8-4"], false);
    tick(&ctx, &mut app);
    let relay = app.detection.as_ref().unwrap().attachment_key("8-2.1");
    let independent = app.detection.as_ref().unwrap().attachment_key("8-4");
    source.guitar(relay.clone());
    source.finish(independent, SimulatedGuitar::Silent);
    tick(&ctx, &mut app);

    let mut fake = std::collections::BTreeMap::new();
    for entry in &mut app.tabs.entries {
        let Some(device) = &entry.device else {
            continue;
        };
        let key = &device.device.key;
        let is_guitar = key.family_id == "variax";
        let state = Rc::new(RefCell::new(FakeSync::default()));
        entry.editor = Box::new(SyncEditor {
            state: state.clone(),
            total: if is_guitar { 60 } else { 128 }.try_into().unwrap(),
            consent: is_guitar,
        });
        fake.insert((key.attachment.path.as_str(), key.family_id), state);
    }
    let pod = fake[&("8-2.1", "podxt")].clone();
    let guitar = fake[&("8-2.1", "variax")].clone();
    let other = fake[&("8-4", "podxt")].clone();
    drop(fake);
    app.startup_connection = true;
    app.connection_inventory = Default::default();
    app.connections = Default::default();
    tick(&ctx, &mut app);
    let window = frame(&ctx, &mut app, vec![]);
    assert!(!has_label(&window.shapes, "Temporarily switch presets?"));
    assert!(!has_label(&window.shapes, "Skip"));
    assert_eq!(guitar.borrow().starts, 0);
    assert_eq!(pod.borrow().starts, 1);
    assert_eq!(other.borrow().starts, 1);

    let guitar_attachment = app
        .connection_inventory
        .attachment_for_test("8-2.1", "variax");
    pod.borrow_mut().update = Some(Reading(127));
    other.borrow_mut().update = Some(Reading(17));
    let overlapping = frame(&ctx, &mut app, vec![]);
    assert!(has_label(&overlapping.shapes, "Model Sync 127 of 128"));
    assert!(has_label(&overlapping.shapes, "Model Sync 17 of 128"));
    assert!(has_label(
        &overlapping.shapes,
        "Waiting to sync · the PODxt Live connection"
    ));

    // Reporting the last entry is still in progress. Checked release is the
    // separate success event and the queued transport can then acquire.
    pod.borrow_mut().update = Some(Reading(128));
    other.borrow_mut().update = Some(Reading(41));
    let finishing = frame(&ctx, &mut app, vec![]);
    assert!(has_label(&finishing.shapes, "Model Sync 128 of 128"));
    assert!(!has_label(&finishing.shapes, "Model Sync Complete"));
    assert_eq!(guitar.borrow().starts, 0);
    assert!(has_label(
        &finishing.shapes,
        "Waiting to sync · the PODxt Live connection"
    ));

    pod.borrow_mut().update = Some(Finished(Ok(())));
    other.borrow_mut().update = Some(Finished(Err("Partial read".into())));
    frame(&ctx, &mut app, vec![]);
    frame(&ctx, &mut app, vec![]);
    assert_eq!(guitar.borrow().starts, 1);
    guitar.borrow_mut().update = Some(WaitingForRig);
    frame(&ctx, &mut app, vec![]);
    guitar.borrow_mut().update = Some(Reading(19));
    let partial = frame(&ctx, &mut app, vec![]);
    assert!(has_label(&partial.shapes, "Model Sync Complete"));
    assert!(has_label(&partial.shapes, "Model Sync 19 of 60"));
    assert!(has_label(&partial.shapes, "Partial read"));
    assert!(has_label(&partial.shapes, "Retry"));

    let other_attachment = app.connection_inventory.attachment_for_test("8-4", "podxt");
    app.connection_sync_action(connections::Action::Retry(other_attachment), &ctx);
    guitar.borrow_mut().update = Some(Reading(23));
    frame(&ctx, &mut app, vec![]);
    assert_eq!(other.borrow().starts, 2);

    source.usb_paths(&["8-4"], false);
    guitar.borrow_mut().update = Some(Finished(Ok(())));
    other.borrow_mut().update = Some(Reading(62));
    tick(&ctx, &mut app);
    other.borrow_mut().update = Some(Reading(62));
    let lost = frame(&ctx, &mut app, vec![]);
    assert!(has_label(&lost.shapes, "Disconnected"));
    assert!(!has_label(&lost.shapes, "Model Sync Complete"));
    assert!(has_label(&lost.shapes, "Model Sync 62 of 128"));

    app.connection_sync_action(connections::Action::Retry(guitar_attachment), &ctx);
    assert_eq!(guitar.borrow().starts, 1);
    assert_eq!(other.borrow().cancellations, 0);
}

#[test]
fn shared_tab_loading_covers_both_families_and_queued_and_running_cancel() {
    use tabs::SyncUpdate::{Finished, Reading, WaitingForRig};
    let StartupRig {
        ctx,
        mut app,
        pod,
        guitar,
        ..
    } = startup_rig_with_fake_downloads();
    pod.borrow_mut().shared_presentation = true;
    guitar.borrow_mut().shared_presentation = true;
    app.startup_connection = false;
    app.connections.dismiss();
    let pod_tab = entries(&app)
        .into_iter()
        .find(|(family, _, _)| *family == "podxt")
        .unwrap()
        .1;
    let guitar_tab = entries(&app)
        .into_iter()
        .find(|(family, _, _)| *family == "variax")
        .unwrap()
        .1;
    app.tabs.active = Some(pod_tab);
    pod.borrow_mut().update = Some(WaitingForRig);
    let waiting = frame(&ctx, &mut app, vec![]);
    assert!(has_label(&waiting.shapes, "Waiting for PODxt Live sync…"));
    assert!(has_label(&waiting.shapes, "Cancel library read"));
    assert!(!has_label(&waiting.shapes, "Reconnecting…"));
    assert!(!has_label(
        &waiting.shapes,
        "No Variax library is available"
    ));
    pod.borrow_mut().update = Some(Reading(26));
    let reading = frame(&ctx, &mut app, vec![]);
    assert!(has_label(&reading.shapes, "Reading library · 26/128"));
    app.tabs.active = Some(guitar_tab);
    let queued = frame(&ctx, &mut app, vec![]);
    assert!(has_label(&queued.shapes, "Waiting for PODxt Live sync…"));
    assert!(has_label(&queued.shapes, "Cancel guitar read"));
    assert!(!has_label(&queued.shapes, "Download from guitar…"));
    assert!(!has_label(
        &queued.shapes,
        "Follow paused while the rig is in use."
    ));
    click_sync_label(&ctx, &mut app, "Cancel guitar read");
    app.tabs.active = Some(pod_tab);
    click_sync_label(&ctx, &mut app, "Cancel library read");
    assert_eq!(pod.borrow().cancellations, 1);
    let stopping = frame(&ctx, &mut app, vec![]);
    assert!(has_label(&stopping.shapes, "Stopping read…"));
    pod.borrow_mut().update = Some(Finished(Err("Read cancelled".into())));
    let failed = frame(&ctx, &mut app, vec![]);
    assert!(has_label(
        &failed.shapes,
        "Could not read the PODxt Live library"
    ));
    assert!(has_label(&failed.shapes, "Read cancelled"));
    frame(&ctx, &mut app, vec![]);
    assert_eq!(guitar.borrow().starts, 0);

    let StartupRig {
        ctx,
        mut app,
        pod,
        guitar,
        ..
    } = startup_rig_with_fake_downloads();
    pod.borrow_mut().shared_presentation = true;
    guitar.borrow_mut().shared_presentation = true;
    app.startup_connection = false;
    app.connections.dismiss();
    pod.borrow_mut().update = Some(Finished(Ok(())));
    frame(&ctx, &mut app, vec![]);
    frame(&ctx, &mut app, vec![]);
    app.tabs.active = Some(
        entries(&app)
            .into_iter()
            .find(|(family, _, _)| *family == "variax")
            .unwrap()
            .1,
    );
    guitar.borrow_mut().update = Some(Reading(19));
    let reading = frame(&ctx, &mut app, vec![]);
    assert!(has_label(&reading.shapes, "Reading guitar library · 19/60"));
    assert!(has_label(&reading.shapes, "Cancel guitar read"));
    guitar.borrow_mut().gain = 1; // Simulate an explicitly opened, edited offline file.
    let file = frame(&ctx, &mut app, vec![]);
    assert!(has_label(&file.shapes, "Reading guitar library · 19/60"));
    assert!(has_label(&file.shapes, "Test gain 1"));
    assert!(!has_label(&file.shapes, "Download from guitar…"));
    click_sync_label(&ctx, &mut app, "Increase test gain");
    assert_eq!(guitar.borrow().gain, 2);
    click_sync_label(&ctx, &mut app, "Cancel guitar read");
    assert_eq!(guitar.borrow().cancellations, 1);
    let stopping = frame(&ctx, &mut app, vec![]);
    assert!(has_label(&stopping.shapes, "Stopping read…"));
    guitar.borrow_mut().update = Some(Finished(Err("Read cancelled".into())));
    frame(&ctx, &mut app, vec![]);
    assert_eq!(guitar.borrow().starts, 1);
}

fn visible_label_position(view: &egui::FullOutput, label: &str) -> Option<Pos2> {
    fn position(shape: &egui::Shape, label: &str) -> Option<Pos2> {
        match shape {
            egui::Shape::Text(text) if text.galley.text() == label => {
                Some(text.pos + text.galley.rect.center().to_vec2())
            }
            egui::Shape::Vec(children) => children.iter().find_map(|shape| position(shape, label)),
            _ => None,
        }
    }
    view.shapes
        .iter()
        .filter_map(|shape| {
            position(&shape.shape, label).filter(|pos| shape.clip_rect.contains(*pos))
        })
        .max_by(|a, b| a.y.total_cmp(&b.y))
}

fn click_sync_label(ctx: &egui::Context, app: &mut Workbench, label: &str) -> egui::FullOutput {
    let view = frame(ctx, app, vec![]);
    let pos =
        visible_label_position(&view, label).unwrap_or_else(|| panic!("{label} is not visible"));
    let pointer = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    frame(
        ctx,
        app,
        vec![egui::Event::PointerMoved(pos), pointer(true)],
    );
    frame(ctx, app, vec![pointer(false)])
}

fn home_button_id(
    ctx: &egui::Context,
    app: &Workbench,
    key: &super::super::detection::DeviceKey,
    offline: bool,
) -> egui::Id {
    let attachment = app
        .connection_inventory
        .attachment_for_test(&key.attachment.path, key.family_id);
    let kind = if offline { "home-offline" } else { "home-live" };
    ctx.data(|data| {
        data.get_temp(egui::Id::new((
            kind,
            attachment.device,
            attachment.generation,
        )))
        .expect("Home card action")
    })
}

fn click_home_button(
    ctx: &egui::Context,
    app: &mut Workbench,
    key: &super::super::detection::DeviceKey,
    offline: bool,
) -> egui::FullOutput {
    frame(ctx, app, vec![]);
    let id = home_button_id(ctx, app, key, offline);
    let pos = ctx
        .read_response(id)
        .expect("visible Home action")
        .rect
        .center();
    let pointer = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    frame(
        ctx,
        app,
        vec![egui::Event::PointerMoved(pos), pointer(true)],
    );
    frame(ctx, app, vec![pointer(false)])
}

#[cfg(feature = "usb")]
#[derive(Default)]
struct SilentStartupMidi {
    mac_route: bool,
    elapsed: Duration,
    writes: Vec<Vec<u8>>,
}

#[cfg(feature = "usb")]
impl line6_devices::session::Link for SilentStartupMidi {
    fn route_class(&self) -> line6_devices::session::RouteClass {
        use line6_devices::session::RouteClass;
        if self.mac_route {
            RouteClass::MacUsbInterrupt
        } else {
            RouteClass::LinuxPodxtRawMidi
        }
    }

    fn path(&self) -> line6_devices::session::Path {
        line6_devices::session::Path::PodxtMidi
    }

    fn write(&mut self, bytes: &[u8]) -> Result<(), String> {
        self.writes.push(bytes.to_vec());
        Ok(())
    }

    fn read(&mut self, wait: Duration) -> Result<Option<Vec<u8>>, String> {
        self.elapsed += wait;
        Ok(None)
    }

    fn elapsed(&self) -> Duration {
        self.elapsed
    }

    fn pause(&mut self, wait: Duration) {
        self.elapsed += wait;
    }
}

#[cfg(feature = "usb")]
fn wait_for_connection_frame(
    ctx: &egui::Context,
    app: &mut Workbench,
    scan: bool,
    label: &str,
) -> egui::FullOutput {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if scan {
            app.next_detection = Instant::now();
        }
        let output = frame(ctx, app, vec![]);
        if has_label(&output.shapes, label) {
            return output;
        }
        assert!(Instant::now() < deadline, "missing card label {label}");
        std::thread::yield_now();
    }
}

#[cfg(feature = "usb")]
#[test]
fn silent_podxt_publishes_with_retry_on_linux_and_macos_in_every_launch_view() {
    use super::super::detection::{SimulatedJobKind, identify_and_release, simulate_podxt_startup};
    use line6_devices::identity::REQUEST;
    use std::sync::Arc;

    let directory = tempfile::tempdir().unwrap();
    let preset = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/editor-preset.vwm");
    for mac in [false, true] {
        for mode in [
            vec![],
            vec![],
            vec![preset.display().to_string()],
            vec!["--tab".into(), "controls".into()],
            vec![
                "--screenshot".into(),
                directory.path().join("unused.png").display().to_string(),
            ],
        ] {
            let ctx = egui::Context::default();
            let options = parse_options(
                ["--data-dir".into(), directory.path().display().to_string()]
                    .into_iter()
                    .chain(mode),
                directory.path(),
            )
            .unwrap();
            let mut app = Workbench::from_options(&ctx, options);
            let source = FakePresence::default();
            source.usb(true, false);
            source.0.borrow_mut().registry_id = mac.then_some(30);
            app.detection = Some(DetectionService::new(Box::new(source)).with_fixture_worker(
                Arc::new(move |job, cancel, trace, publish| {
                    assert_eq!(job.kind, SimulatedJobKind::Initial);
                    if mac {
                        return simulate_podxt_startup(
                            cancel,
                            SilentStartupMidi {
                                mac_route: true,
                                ..Default::default()
                            },
                        );
                    }
                    identify_and_release(
                        cancel,
                        trace,
                        publish,
                        (),
                        || Ok(SilentStartupMidi::default()),
                        |link| {
                            assert_eq!(link.writes, [REQUEST]);
                            Ok::<_, String>(())
                        },
                        Duration::from_secs(2),
                    )
                    .unwrap_err()
                }),
            ));

            let output = wait_for_connection_frame(&ctx, &mut app, true, "USB identity unverified");
            assert!(has_label(&output.shapes, "Retry"));
            assert!(!has_label(&output.shapes, "Checking connection…"));
        }
    }
}

#[cfg(all(feature = "usb", target_os = "linux"))]
#[test]
fn podxt_power_on_permanent_permission_denial_keeps_visible_retry() {
    use super::super::detection::{SimulatedJobKind, identify_and_release};
    use line6_devices::transport::rawmidi::open_podxt_with;
    use std::{cell::Cell, io, sync::Arc, sync::atomic::Ordering};

    let (ctx, mut app, source) = fixture();
    app.startup_connection = true;
    app.detection = Some(
        DetectionService::new(Box::new(source.clone())).with_fixture_worker(Arc::new(
            move |job, cancel, trace, publish| {
                assert_eq!(job.kind, SimulatedJobKind::Initial);
                let attempts = Cell::new(0);
                let waits = Cell::new(0);
                let result = identify_and_release(
                    cancel,
                    trace,
                    publish,
                    (),
                    || {
                        open_podxt_with::<SilentStartupMidi>(
                            Path::new("/dev/snd/midiC3D0"),
                            || {
                                attempts.set(attempts.get() + 1);
                                Err(io::Error::from_raw_os_error(libc::EACCES))
                            },
                            || cancel.load(Ordering::Relaxed),
                            |_| waits.set(waits.get() + 1),
                        )
                    },
                    |_| -> Result<(), String> { panic!("a denied open has no link to release") },
                    Duration::from_secs(2),
                );
                assert_eq!((attempts.get(), waits.get()), (21, 20));
                result.unwrap_err()
            },
        )),
    );

    // The USB cable is already connected while the unit is off. Linux sees
    // its USB attachment and ALSA endpoint only after the unit powers on.
    tick(&ctx, &mut app);
    source.usb(true, false);
    let output = wait_for_connection_frame(&ctx, &mut app, true, "USB identity unverified");
    assert!(has_label(&output.shapes, "Retry"));
    assert!(has_label(
        &output.shapes,
        &format!(
            "PODxt Live identity: /dev/snd/midiC3D0: {}",
            io::Error::from_raw_os_error(libc::EACCES)
        )
    ));
}

#[cfg(feature = "usb")]
#[test]
fn mac_startup_publishes_pod_while_late_guitar_identity_remains_in_flight() {
    use super::super::detection::SimulatedStartupReport;
    use std::sync::{Arc, Mutex, mpsc};
    let (ctx, mut app, source) = fixture();
    app.startup_connection = true;
    source.usb(true, false);
    source.0.borrow_mut().registry_id = Some(30);
    let (finish, blocked) = mpsc::channel();
    let blocked = Mutex::new(blocked);
    app.detection = Some(
        DetectionService::new(Box::new(source.clone())).with_fixture_worker(Arc::new(
            move |_, _, _, publish| {
                publish
                    .send(SimulatedStartupReport::MacPodReady("3.01"))
                    .unwrap();
                blocked.lock().unwrap().recv().unwrap();
                SimulatedOutcome::Finished {
                    pod_firmware: Some("3.01"),
                    guitar: SimulatedGuitar::Verified("3.10"),
                }
            },
        )),
    );
    let pod = wait_for_connection_frame(&ctx, &mut app, true, "PODxt Live Connected");
    assert!(!has_label(&pod.shapes, "Variax 300/600 Connected"));
    assert_eq!(
        entries(&app)
            .iter()
            .filter(|entry| entry.0 == "podxt")
            .count(),
        1
    );
    finish.send(()).unwrap();
    let late = wait_for_connection_frame(&ctx, &mut app, true, "Variax 300/600 Connected");
    assert!(has_label(&late.shapes, "PODxt Live Connected"));
    assert_eq!(
        entries(&app)
            .iter()
            .filter(|entry| entry.0 == "variax")
            .count(),
        1
    );
}

#[cfg(feature = "usb")]
#[test]
fn startup_port_close_can_block_through_quit_without_hiding_timeout_or_retaining_the_rig_lease() {
    use super::super::detection::{PODXT_RELEASE_HUNG, identify_and_release};
    use line6_devices::{
        identity::REQUEST,
        session::{RouteClass, Stage, observe_boundary},
    };
    use std::sync::{Arc, Mutex, mpsc};
    use variax_workbench::session_log::{SessionLog, Severity};

    let (ctx, mut app, source) = fixture();
    let directory = tempfile::tempdir().unwrap();
    let (log, guard) =
        SessionLog::open_lossless_for_test(Some(directory.path().into()), Severity::Trace);
    app.session_log_panel.use_log(log.clone());
    app.startup_connection = true;
    source.usb(true, false);
    let lock_path = directory.path().join("fake-rig.lock");
    let lease = fs::File::create(&lock_path).unwrap();
    lease.try_lock().unwrap();
    let contender = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&lock_path)
        .unwrap();
    let (closing, close_started) = mpsc::channel();
    let (close, blocked) = mpsc::channel::<()>();
    let release = Mutex::new(Some((lease, blocked)));
    app.detection = Some(
        DetectionService::new(Box::new(source)).with_fixture_worker(Arc::new(
            move |_, cancel, trace, publish| {
                let (lease, blocked) = release.lock().unwrap().take().unwrap();
                let closing = closing.clone();
                identify_and_release(
                    cancel,
                    trace,
                    publish,
                    lease,
                    || Ok(SilentStartupMidi::default()),
                    move |link| {
                        assert_eq!(link.writes, [REQUEST]);
                        observe_boundary(RouteClass::LinuxPodxtRawMidi, Stage::Release, || {
                            closing.send(()).unwrap();
                            // Indefinitely blocked until the test has already observed Quit.
                            let _ = blocked.recv();
                            Ok::<_, String>(())
                        })
                    },
                    Duration::from_millis(500),
                )
                .unwrap_err()
            },
        )),
    );

    tick(&ctx, &mut app);
    close_started.recv_timeout(Duration::from_secs(5)).unwrap();
    let output = wait_for_connection_frame(&ctx, &mut app, false, "USB identity unverified");
    assert!(has_label(&output.shapes, "Retry"));
    assert!(has_label(
        &output.shapes,
        "PODxt Live identity: No PODxt identity answered."
    ));
    assert!(matches!(
        contender.try_lock(),
        Err(std::fs::TryLockError::WouldBlock)
    ));

    app.request_close(&ctx);
    wait_for_connection_frame(&ctx, &mut app, false, PODXT_RELEASE_HUNG);
    assert!(!app.permit_close);
    assert!(matches!(
        contender.try_lock(),
        Err(std::fs::TryLockError::WouldBlock)
    ));
    let quit_deadline = Instant::now() + Duration::from_secs(5);
    while !app.permit_close {
        assert!(
            Instant::now() < quit_deadline,
            "Quit stalled on the detached close"
        );
        std::thread::sleep(Duration::from_millis(10));
        frame(&ctx, &mut app, vec![]);
    }
    contender
        .try_lock()
        .expect("Quit releases the lease even while close is blocked");

    let path = log.status().path.unwrap();
    drop(guard);
    let text = fs::read_to_string(path).unwrap();
    let records = connection_records(&text);
    assert_eq!(
        records
            .iter()
            .filter(|r| r["stage"] == "release"
                && r["reason"] == "release_hung"
                && r["severity"] == "WARN")
            .count(),
        1,
        "{text}"
    );
    // Let the detached fixture thread exit after the assertions.
    close.send(()).unwrap();
}

#[cfg(feature = "usb")]
#[test]
fn startup_reports_another_workbench_while_the_lock_is_held_and_offers_retry() {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };

    let (ctx, mut app, source) = fixture();
    app.startup_connection = true;
    source.usb(true, false);
    let busy = Arc::new(AtomicBool::new(true));
    let worker_busy = Arc::clone(&busy);
    app.detection = Some(
        DetectionService::new(Box::new(source)).with_fixture_worker(Arc::new(move |_, _, _, _| {
            if worker_busy.load(Ordering::Acquire) {
                SimulatedOutcome::OtherProcessBusy
            } else {
                SimulatedOutcome::Finished {
                    pod_firmware: None,
                    guitar: SimulatedGuitar::Unavailable("PODxt retry ran".into()),
                }
            }
        })),
    );
    let first = wait_for_connection_frame(
        &ctx,
        &mut app,
        true,
        "Another Workbench is using the PODxt Live — close it first.",
    );
    assert!(has_label(&first.shapes, "Retry"));
    assert!(!has_label(&first.shapes, "Checking connection…"));
    busy.store(false, Ordering::Release);
    click_sync_label(&ctx, &mut app, "Retry");
    wait_for_connection_frame(&ctx, &mut app, true, "PODxt retry ran");
}

#[test]
fn launch_splash_is_first_then_returns_to_the_movable_popup_after_reconnect() {
    let ctx = egui::Context::default();
    let directory = tempfile::tempdir().unwrap();
    let options = parse_options(
        ["--data-dir".into(), directory.path().display().to_string()],
        directory.path(),
    )
    .unwrap();
    let mut app = Workbench::from_options(&ctx, options);
    let source = FakePresence::default();
    app.detection = Some(DetectionService::new(Box::new(source.clone())));
    source.usb(true, false);

    let first = frame(&ctx, &mut app, vec![]);
    assert!(has_label(&first.shapes, "Device connections"));
    assert!(has_label(&first.shapes, "Checking connection…"));
    assert!(has_label(&first.shapes, "Edit offline"));
    assert!(!has_label(&first.shapes, "Home"));
    assert!(!has_label(&first.shapes, "Detect devices"));

    let old = app.detection.as_ref().unwrap().attachment_key("8-2.1");
    let pod = Rc::new(RefCell::new(FakeSync::default()));
    app.tabs.entries[0].editor = Box::new(SyncEditor {
        state: pod.clone(),
        total: 128.try_into().unwrap(),
        consent: true,
    });
    source.finish(old.clone(), SimulatedGuitar::Silent);
    tick(&ctx, &mut app);
    let syncing = frame(&ctx, &mut app, vec![]);
    assert!(!has_label(&syncing.shapes, "Temporarily switch presets?"));
    assert!(!has_label(&syncing.shapes, "Home"));
    assert_eq!(pod.borrow().starts, 1);
    pod.borrow_mut().update = Some(tabs::SyncUpdate::Reading(29));
    let progress = frame(&ctx, &mut app, vec![]);
    assert!(has_label(&progress.shapes, "Model Sync 29 of 128"));
    assert!(!has_label(&progress.shapes, "Home"));

    pod.borrow_mut().update = Some(tabs::SyncUpdate::Finished(Err(
        "Injected read failure".into()
    )));
    let failed = frame(&ctx, &mut app, vec![]);
    assert!(has_label(&failed.shapes, "Injected read failure"));
    assert!(has_label(&failed.shapes, "Retry"));
    assert!(has_label(&failed.shapes, "Edit offline"));
    assert!(!has_label(&failed.shapes, "Home"));
    click_sync_label(&ctx, &mut app, "Retry");
    frame(&ctx, &mut app, vec![]);
    assert!(app.startup_connection);
    assert_eq!(pod.borrow().starts, 2);

    let entry_frame = click_sync_label(&ctx, &mut app, "Edit offline");
    assert!(!has_label(&entry_frame.shapes, "Home"));
    assert_eq!(pod.borrow().cancellations, 0);
    let home = frame(&ctx, &mut app, vec![]);
    assert!(has_label(&home.shapes, "Home"));
    assert!(!has_label(&home.shapes, "Device connections"));

    let retired = app.tabs.entries[0]
        .device
        .as_ref()
        .unwrap()
        .device
        .key
        .clone();
    source.usb(false, false);
    tick(&ctx, &mut app);
    frame(&ctx, &mut app, vec![]);
    source.usb(true, false);
    tick(&ctx, &mut app);
    let new = app.detection.as_ref().unwrap().attachment_key("8-2.1");
    source.finish(new, SimulatedGuitar::Silent);
    tick(&ctx, &mut app);
    let reconnected = frame(&ctx, &mut app, vec![]);
    assert!(has_label(&reconnected.shapes, "Home"));
    assert!(has_label(&reconnected.shapes, "Device connections"));
    assert!(!has_label(
        &reconnected.shapes,
        "Reconnected after disconnect"
    ));
    assert!(has_label(&reconnected.shapes, "Close"));
    app.apply_device_event(
        app.tabs.entries[0].id,
        tabs::DeviceEvent::GuitarCleanupWarning {
            attachment: retired,
            message: "USB release could not be verified.".into(),
        },
    );
    let diagnostic = frame(&ctx, &mut app, vec![]);
    assert!(has_label(
        &diagnostic.shapes,
        "Earlier Variax download on USB 8-2.1: USB release could not be verified."
    ));
    assert!(has_label(&diagnostic.shapes, "PODxt Live Connected"));
}

struct StartupRig {
    ctx: egui::Context,
    app: Workbench,
    source: FakePresence,
    pod: Rc<RefCell<FakeSync>>,
    guitar: Rc<RefCell<FakeSync>>,
}

#[test]
fn group_checked_release_failure_does_not_start_paired_download() {
    let StartupRig {
        ctx,
        mut app,
        pod,
        guitar,
        ..
    } = startup_rig_with_fake_downloads();
    assert_eq!(guitar.borrow().starts, 0);
    pod.borrow_mut().update = Some(tabs::SyncUpdate::CleanupFailed(
        "Checked release failed".into(),
    ));
    for _ in 0..3 {
        frame(&ctx, &mut app, vec![]);
    }
    assert_eq!(guitar.borrow().starts, 0);
}

// Exercise a guitar that appears while the PODxt is already reading.
fn startup_rig_with_fake_downloads() -> StartupRig {
    startup_rig_with_log(None)
}

#[test]
fn startup_waits_for_paired_sync_and_publishes_guitar_card_progress_on_both_routes() {
    use super::super::shell_tests::session_log::shell_records;
    use variax_workbench::session_log::{SessionLog, Severity};
    for registry in [None, Some(30)] {
        let folder = tempfile::tempdir().unwrap();
        let (log, guard) =
            SessionLog::open_lossless_for_test(Some(folder.path().into()), Severity::Trace);
        let StartupRig {
            ctx,
            mut app,
            pod,
            guitar,
            ..
        } = startup_rig_with_log_and_registry(Some(log.clone()), registry);
        let pod_tab = entries(&app)[0].1;
        let guitar_tab = entries(&app)[1].1;
        let pod_attachment = app
            .connection_inventory
            .attachment_for_test("8-2.1", "podxt");
        let active = app.tabs.active;
        assert_eq!(guitar.borrow().starts, 0);

        pod.borrow_mut().update = Some(tabs::SyncUpdate::Finished(Ok(())));
        frame(&ctx, &mut app, vec![]);
        app.connection_inventory.expire_auto_open_for_test();

        guitar.borrow_mut().update = Some(tabs::SyncUpdate::Reading(19));
        let progress = frame(&ctx, &mut app, vec![]);
        assert_eq!(guitar.borrow().starts, 1);
        assert!(app.startup_connection);
        assert_eq!(app.tabs.active, active);
        assert!(!has_label(&progress.shapes, "Home"));
        assert!(!has_label(&progress.shapes, "Open editor"));
        app.apply_connection_action(Some(connections::Action::OpenEditor(pod_attachment)), &ctx);
        assert!(app.startup_connection);

        guitar.borrow_mut().update = Some(tabs::SyncUpdate::Reading(31));
        let progress = frame(&ctx, &mut app, vec![]);
        assert!(has_label(&progress.shapes, "Model Sync 31 of 60"));
        guitar.borrow_mut().update = Some(tabs::SyncUpdate::Finished(Ok(())));
        let completed = frame(&ctx, &mut app, vec![]);
        assert!(app.startup_connection);
        assert!(has_label(&completed.shapes, "Model Sync Complete"));

        app.connection_inventory.expire_auto_open_for_test();
        frame(&ctx, &mut app, vec![]);
        assert!(!app.startup_connection);
        assert_eq!(app.tabs.active, Some(pod_tab));
        assert_eq!(entries(&app)[1].1, guitar_tab);
        frame(&ctx, &mut app, vec![]);
        drop(app);
        drop(guard);
        let text = fs::read_to_string(log.status().path.unwrap()).unwrap();
        let cards: Vec<serde_json::Value> = text
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .filter(|row: &serde_json::Value| {
                row["category"] == "connection_card" && row["endpoint"] == "variax"
            })
            .collect();
        let progress = cards.iter().position(|row| {
            row["status"] == "sync_progress" && row["done"] == 31 && row["total"] == 60
        });
        let complete = cards
            .iter()
            .position(|row| row["status"] == "sync_complete");
        assert!(
            matches!((progress, complete), (Some(p), Some(c)) if p < c),
            "{text}"
        );
        let opened = shell_records(&text)
            .into_iter()
            .filter(|record| {
                record["action"]["id"] == "open_connected_editor"
                    && record["action"]["input"] == "window"
            })
            .count();
        assert_eq!(opened, 2, "{text}");
    }
}

#[test]
fn disconnect_before_auto_open_drops_the_pending_generation() {
    let StartupRig {
        ctx,
        mut app,
        source,
        pod,
        ..
    } = startup_rig_with_fake_downloads();
    pod.borrow_mut().update = Some(tabs::SyncUpdate::Finished(Ok(())));
    frame(&ctx, &mut app, vec![]);
    let active = app.tabs.active;
    source.usb(false, false);
    tick(&ctx, &mut app);
    source.usb(true, false);
    tick(&ctx, &mut app);
    app.connection_inventory.expire_auto_open_for_test();
    frame(&ctx, &mut app, vec![]);
    assert!(app.startup_connection);
    assert_eq!(app.tabs.active, active);
}

#[test]
fn unsupported_device_at_completion_boundary_is_not_opened() {
    let StartupRig {
        ctx, mut app, pod, ..
    } = startup_rig_with_fake_downloads();
    pod.borrow_mut().update = Some(tabs::SyncUpdate::Finished(Ok(())));
    frame(&ctx, &mut app, vec![]);
    let active = app.tabs.active;
    app.tabs.entries[0].device.as_mut().unwrap().device.support = DeviceSupport::FileEditingOnly;
    app.connection_inventory.expire_auto_open_for_test();
    frame(&ctx, &mut app, vec![]);
    assert!(app.startup_connection);
    assert_eq!(app.tabs.active, active);
    assert_eq!(
        app.connection_inventory.pending_auto_open_count_for_test(),
        0
    );
}

#[test]
fn pod_only_sync_opens_its_existing_tab_without_a_second_read() {
    let (ctx, mut app, source) = fixture();
    app.startup_connection = true;
    source.usb(true, false);
    tick(&ctx, &mut app);
    let attachment = app.detection.as_ref().unwrap().attachment_key("8-2.1");
    let state = Rc::new(RefCell::new(FakeSync::default()));
    app.tabs.entries[0].editor = Box::new(SyncEditor {
        state: state.clone(),
        total: 128.try_into().unwrap(),
        consent: false,
    });
    source.finish(attachment, SimulatedGuitar::Silent);
    tick(&ctx, &mut app);
    assert_eq!(state.borrow().starts, 1);
    let tab = entries(&app)[0].1;
    state.borrow_mut().update = Some(tabs::SyncUpdate::Finished(Ok(())));
    frame(&ctx, &mut app, vec![]);
    app.connection_inventory.expire_auto_open_for_test();
    frame(&ctx, &mut app, vec![]);
    assert!(!app.startup_connection);
    assert_eq!(app.tabs.active, Some(tab));
    assert_eq!(entries(&app).len(), 1);
    assert_eq!(state.borrow().starts, 1);
}

#[test]
fn guitar_reconnect_requires_verified_model_within_the_session() {
    let StartupRig {
        mut app, guitar, ..
    } = startup_rig_with_fake_downloads();
    guitar.borrow_mut().complete_library = true;
    let index = app
        .tabs
        .entries
        .iter()
        .position(|entry| entry.family.info().id == "variax")
        .unwrap();
    let entry = &mut app.tabs.entries[index];
    entry.remember_connection_library();
    let original = entry.device.as_ref().unwrap().device.clone();
    assert!(entry.reuses_library(&original));
    let mut host_replaced = original.clone();
    host_replaced.key.attachment.generation += 1;
    assert!(entry.reuses_library(&host_replaced));
    let mut firmware_changed = original.clone();
    firmware_changed.support = DeviceSupport::Verified("4.00");
    assert!(entry.reuses_library(&firmware_changed));
    let mut model_changed = original.clone();
    model_changed.model = "Other Variax";
    assert!(!entry.reuses_library(&model_changed));
}

#[test]
fn edit_offline_keeps_both_startup_downloads_running_in_either_order() {
    use tabs::SyncUpdate::Finished;
    for pod_finished in [false, true] {
        let StartupRig {
            ctx,
            mut app,
            pod,
            guitar,
            ..
        } = startup_rig_with_fake_downloads();
        if pod_finished {
            pod.borrow_mut().update = Some(Finished(Ok(())));
            frame(&ctx, &mut app, vec![]);
            frame(&ctx, &mut app, vec![]);
            assert_eq!(guitar.borrow().starts, 1);
        }
        app.apply_connection_action(Some(connections::Action::EditOffline), &ctx);
        assert!(!app.startup_connection);
        assert!(app.connections.progress_hidden());
        assert_eq!(pod.borrow().cancellations, 0);
        assert_eq!(guitar.borrow().cancellations, 0);
        if !pod_finished {
            pod.borrow_mut().update = Some(Finished(Ok(())));
            frame(&ctx, &mut app, vec![]);
            frame(&ctx, &mut app, vec![]);
        }
        assert_eq!(guitar.borrow().starts, 1);
        guitar.borrow_mut().update = Some(Finished(Ok(())));
        frame(&ctx, &mut app, vec![]);
        assert!(pod.borrow().complete_library);
        assert!(guitar.borrow().complete_library);
        assert_eq!(guitar.borrow().cancellations, 0);
    }
}

#[test]
fn opening_offline_editor_keeps_sync_running() {
    let StartupRig {
        ctx,
        mut app,
        pod,
        guitar,
        ..
    } = startup_rig_with_fake_downloads();
    app.apply_connection_action(Some(connections::Action::OpenOfflineEditor("podxt")), &ctx);
    assert!(!app.startup_connection);
    assert!(app.connections.progress_hidden());
    assert_eq!(pod.borrow().cancellations, 0);
    assert_eq!(guitar.borrow().cancellations, 0);
}

#[test]
fn editing_offline_logs_background_without_cancelling_sync() {
    use variax_workbench::session_log::{SessionLog, Severity};
    let folder = tempfile::tempdir().unwrap();
    let (log, guard) =
        SessionLog::open_lossless_for_test(Some(folder.path().to_owned()), Severity::Trace);
    let StartupRig {
        ctx,
        mut app,
        pod,
        guitar,
        ..
    } = startup_rig_with_log(Some(log.clone()));
    app.apply_connection_action(Some(connections::Action::EditOffline), &ctx);
    drop(app);
    drop(guard);
    let text = fs::read_to_string(log.status().path.unwrap()).unwrap();
    let records = connection_records(&text);
    assert!(
        records
            .iter()
            .any(|record| record["stage"] == "open_editor" && record["outcome"] == "background")
    );
    assert!(
        !records
            .iter()
            .any(|record| record["outcome"] == "cancelled")
    );
    assert_eq!(pod.borrow().cancellations, 0);
    assert_eq!(guitar.borrow().cancellations, 0);
}

#[cfg(feature = "usb")]
#[test]
fn windows_non_standalone_attachment_logs_its_adapter_route() {
    use line6_devices::session::RouteClass;
    use variax_workbench::session_log::{SessionLog, Severity};

    for winusb_candidate in [true, false] {
        let (ctx, mut app, source) = fixture();
        let folder = tempfile::tempdir().unwrap();
        let (log, guard) =
            SessionLog::open_lossless_for_test(Some(folder.path().into()), Severity::Trace);
        app.session_log_panel.use_log(log.clone());
        source.usb(true, false);
        source.0.borrow_mut().winusb_candidate = Some(winusb_candidate);
        tick(&ctx, &mut app);

        let key = app.detection.as_ref().unwrap().attachment_key("8-2.1");
        assert!(!key.standalone_variax);
        assert_eq!(key.usb_registry_id(), None);
        let (podxt, variax, podxt_log) = if winusb_candidate {
            (
                RouteClass::WindowsPodxtUsb,
                RouteClass::WindowsVariaxViaPodxtUsb,
                "windows_podxt_usb",
            )
        } else {
            (
                RouteClass::Unspecified,
                RouteClass::Unspecified,
                "unspecified",
            )
        };
        assert_eq!(key.routes.podxt_identity, podxt);
        assert_eq!(key.routes.variax, variax);
        assert_eq!(key.routes.podxt_listener, RouteClass::Unspecified);

        if winusb_candidate {
            source.guitar(key);
        } else {
            source.0.borrow_mut().results.insert(
                key,
                SimulatedOutcome::Finished {
                    pod_firmware: None,
                    guitar: SimulatedGuitar::Unavailable("No WinUSB attachment".into()),
                },
            );
        }
        tick(&ctx, &mut app);
        drop(app);
        drop(guard);

        let text = fs::read_to_string(log.status().path.unwrap()).unwrap();
        let records = connection_records(&text);
        let podxt_outcome = if winusb_candidate {
            "verified"
        } else {
            "unavailable"
        };
        assert!(
            records.iter().any(|record| {
                record["stage"] == "verification"
                    && record["endpoint"] == "podxt"
                    && record["route"] == podxt_log
                    && record["outcome"] == podxt_outcome
            }),
            "{text}"
        );
        if winusb_candidate {
            assert!(
                records.iter().any(|record| {
                    record["stage"] == "verification"
                        && record["endpoint"] == "variax"
                        && record["route"] == "windows_variax_via_podxt_usb"
                        && record["outcome"] == "verified"
                }),
                "{text}"
            );
        }
    }
}

fn connection_records(text: &str) -> Vec<serde_json::Value> {
    text.lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
        .filter(|record| record["category"] == "connection")
        .collect()
}

fn startup_rig_with_log(log: Option<variax_workbench::session_log::SessionLog>) -> StartupRig {
    startup_rig_with_log_and_registry(log, None)
}

fn startup_rig_with_log_and_registry(
    log: Option<variax_workbench::session_log::SessionLog>,
    registry: Option<u64>,
) -> StartupRig {
    let (ctx, mut app, source) = fixture();
    source.0.borrow_mut().registry_id = registry;
    #[cfg(feature = "usb")]
    if registry.is_some_and(|id| id & (1 << 63) != 0) {
        source.0.borrow_mut().winusb_candidate = Some(true);
    }
    if let Some(log) = log {
        app.session_log_panel.use_log(log);
    }
    app.startup_connection = true;
    source.usb(true, false);
    tick(&ctx, &mut app);
    let relay = app.detection.as_ref().unwrap().attachment_key("8-2.1");
    let pod = Rc::new(RefCell::new(FakeSync::default()));
    let guitar = Rc::new(RefCell::new(FakeSync::default()));
    app.tabs.entries[0].editor = Box::new(SyncEditor {
        state: pod.clone(),
        total: 128.try_into().unwrap(),
        consent: false,
    });
    source.finish(relay.clone(), SimulatedGuitar::Silent);
    tick(&ctx, &mut app);
    assert_eq!(pod.borrow().starts, 1);

    source.notice(&relay, SimulatedNotice::Connected);
    source.guitar(relay);
    #[cfg(feature = "usb")]
    if registry.is_some_and(|id| id & (1 << 63) == 0) {
        app.detection.as_mut().unwrap().make_mac_identity_due();
    }
    app.next_detection = Instant::now();
    app.poll_detection(&ctx);
    app.tabs.entries[1].editor = Box::new(SyncEditor {
        state: guitar.clone(),
        total: 60.try_into().unwrap(),
        consent: true,
    });
    frame(&ctx, &mut app, vec![]);
    StartupRig {
        ctx,
        app,
        source,
        pod,
        guitar,
    }
}

#[test]
fn opening_the_recovered_startup_editor_dismisses_finished_progress() {
    use tabs::SyncUpdate::Finished;
    use variax_workbench::session_log::{SessionLog, Severity};
    let folder = tempfile::tempdir().unwrap();
    let (log, guard) =
        SessionLog::open_lossless_for_test(Some(folder.path().to_owned()), Severity::Trace);
    let StartupRig {
        ctx,
        mut app,
        source,
        pod,
        guitar,
    } = startup_rig_with_log(Some(log.clone()));
    pod.borrow_mut().update = Some(Finished(Ok(())));
    frame(&ctx, &mut app, vec![]);
    frame(&ctx, &mut app, vec![]);
    assert_eq!(guitar.borrow().starts, 1);
    guitar.borrow_mut().update = Some(Finished(Ok(())));
    frame(&ctx, &mut app, vec![]);

    let relay = app.detection.as_ref().unwrap().attachment_key("8-2.1");
    source.notice(&relay, SimulatedNotice::Disconnected);
    tick(&ctx, &mut app);
    source.notice(&relay, SimulatedNotice::Connected);
    source.guitar(relay);
    tick(&ctx, &mut app);
    let recovered = frame(&ctx, &mut app, vec![]);
    assert!(app.startup_connection);
    assert!(has_label(&recovered.shapes, "Device connections"));
    assert!(!has_label(
        &recovered.shapes,
        "Reconnected after disconnect"
    ));
    assert!(!has_label(
        &recovered.shapes,
        "Earlier session library · source guitar unverified"
    ));
    assert!(!has_label(
        &recovered.shapes,
        "To read the current guitar, choose Download from guitar… in Guitar actions."
    ));

    let guitar_tab = entries(&app)
        .into_iter()
        .find(|(family, ..)| *family == "variax")
        .unwrap()
        .1;
    click_sync_label(&ctx, &mut app, "Open editor");
    assert!(!app.startup_connection);
    assert_eq!(app.tabs.active, Some(guitar_tab));
    assert!(!app.connections.progress_hidden());
    let editor = frame(&ctx, &mut app, vec![]);
    assert!(!has_label(&editor.shapes, "Device connections"));
    assert!(!has_label(&editor.shapes, "Show sync progress"));
    for read in [&pod, &guitar] {
        assert_eq!(read.borrow().starts, 1);
        assert_eq!(read.borrow().cancellations, 0);
    }

    drop(guard);
    let text = fs::read_to_string(log.status().path.unwrap()).unwrap();
    let records = connection_records(&text);
    let detached = records
        .iter()
        .position(|record| {
            record["stage"] == "presence"
                && record["endpoint"] == "variax"
                && record["outcome"] == "detached"
        })
        .unwrap();
    let dismissed = records
        .iter()
        .position(|record| record["stage"] == "open_editor" && record["outcome"] == "dismissed")
        .unwrap();
    assert!(detached < dismissed);
    let ui = super::super::shell_tests::session_log::shell_records(&text);
    assert_eq!(
        records[dismissed]["operation"],
        ui.last().unwrap()["operation"]
    );
    assert!(!text.contains("8-2.1"));
}

#[test]
fn opening_a_completed_startup_editor_keeps_another_failure_inspectable() {
    use tabs::SyncUpdate::Finished;
    let StartupRig {
        ctx,
        mut app,
        pod,
        guitar,
        ..
    } = startup_rig_with_fake_downloads();
    pod.borrow_mut().update = Some(Finished(Ok(())));
    frame(&ctx, &mut app, vec![]);
    frame(&ctx, &mut app, vec![]);
    assert_eq!(guitar.borrow().starts, 1);
    guitar.borrow_mut().update = Some(Finished(Err("Injected checked read failure".into())));
    frame(&ctx, &mut app, vec![]);

    click_sync_label(&ctx, &mut app, "Open editor");
    let editor = frame(&ctx, &mut app, vec![]);
    assert!(!has_label(&editor.shapes, "Device connections"));
    assert!(has_label(&editor.shapes, "Show sync progress"));
    click_sync_label(&ctx, &mut app, "Show sync progress");
    let reopened = frame(&ctx, &mut app, vec![]);
    assert!(has_label(&reopened.shapes, "Injected checked read failure"));
    assert_eq!(guitar.borrow().starts, 1);
    assert_eq!(guitar.borrow().cancellations, 0);
}

#[test]
fn disconnected_completed_startup_card_is_rejected() {
    use tabs::SyncUpdate::Finished;
    let StartupRig {
        ctx,
        mut app,
        source,
        pod,
        guitar,
    } = startup_rig_with_fake_downloads();
    let pod_attachment = app
        .connection_inventory
        .attachment_for_test("8-2.1", "podxt");
    let guitar_attachment = app
        .connection_inventory
        .attachment_for_test("8-2.1", "variax");
    assert_eq!(guitar.borrow().starts, 0);
    pod.borrow_mut().update = Some(Finished(Ok(())));
    frame(&ctx, &mut app, vec![]);
    frame(&ctx, &mut app, vec![]);
    assert_eq!(guitar.borrow().starts, 1);

    source.usb(false, false);
    guitar.borrow_mut().update = Some(Finished(Ok(())));
    tick(&ctx, &mut app);
    let lost = frame(&ctx, &mut app, vec![]);
    assert!(has_label(&lost.shapes, "Disconnected"));
    assert!(!has_label(&lost.shapes, "Open editor"));
    let active = app.tabs.active;
    app.apply_connection_action(Some(connections::Action::OpenEditor(pod_attachment)), &ctx);
    app.apply_connection_action(
        Some(connections::Action::OpenEditor(guitar_attachment)),
        &ctx,
    );
    assert!(app.startup_connection);
    assert_eq!(app.tabs.active, active);
}

#[cfg(feature = "usb")]
#[test]
fn startup_silent_guitar_preflight_withdraws_proof_and_recovers_after_return() {
    use tabs::{SyncRetry, SyncUpdate};
    use variax_workbench::session_log::{SessionLog, Severity};
    let folder = tempfile::tempdir().unwrap();
    let (log, guard) =
        SessionLog::open_lossless_for_test(Some(folder.path().to_owned()), Severity::Trace);
    let StartupRig {
        ctx,
        mut app,
        source,
        pod,
        guitar,
    } = startup_rig_with_log(Some(log.clone()));
    let relay = app.detection.as_ref().unwrap().attachment_key("8-2.1");
    let pod_tab = entries(&app)[0].1;
    assert_eq!(guitar.borrow().starts, 0);
    pod.borrow_mut().update = Some(SyncUpdate::Finished(Ok(())));
    frame(&ctx, &mut app, vec![]);
    frame(&ctx, &mut app, vec![]);
    assert_eq!(guitar.borrow().starts, 1);
    guitar.borrow_mut().update = Some(SyncUpdate::Retry(SyncRetry::IdentitySilent));
    frame(&ctx, &mut app, vec![]);
    assert_eq!(
        entries(&app)[1].2.device.support,
        DeviceSupport::PresenceUncertain
    );
    click_sync_label(&ctx, &mut app, "PODxt Live Connected");
    assert_eq!(app.tabs.active, Some(pod_tab));
    std::thread::sleep(Duration::from_millis(800));
    frame(&ctx, &mut app, vec![]);
    assert_eq!(guitar.borrow().starts, 1);
    source.guitar(relay.clone());
    app.detection
        .as_mut()
        .unwrap()
        .make_linux_guitar_poll_due(&relay);
    tick(&ctx, &mut app);
    assert!(entries(&app)[1].2.verified_attachment().is_some());
    std::thread::sleep(Duration::from_millis(800));
    frame(&ctx, &mut app, vec![]);
    assert_eq!(guitar.borrow().starts, 2);
    guitar.borrow_mut().update = Some(SyncUpdate::Finished(Ok(())));
    frame(&ctx, &mut app, vec![]);
    assert!(guitar.borrow().complete_library);
    drop(app);
    drop(guard);
    let text = fs::read_to_string(log.status().path.unwrap()).unwrap();
    let records = connection_records(&text);
    let warning = records
        .iter()
        .find(|record| {
            record["stage"] == "sweep"
                && record["outcome"] == "unverified"
                && record["reason"] == "identity_silent"
        })
        .unwrap();
    let recovered = records
        .iter()
        .find(|record| {
            record["stage"] == "sweep"
                && record["outcome"] == "recovered"
                && record["caused_by"] == warning["operation"]
        })
        .unwrap();
    assert_eq!(warning["severity"], "WARN");
    assert_eq!(recovered["severity"], "INFO");
    assert!(!text.contains("8-2.1"));
}

#[test]
fn startup_progress_offers_no_cancel_or_skip_while_a_download_waits() {
    let StartupRig {
        ctx,
        mut app,
        pod,
        guitar,
        ..
    } = startup_rig_with_fake_downloads();
    let waiting = frame(&ctx, &mut app, vec![]);
    assert!(!has_label(&waiting.shapes, "Cancel download"));
    assert!(!has_label(&waiting.shapes, "Skip"));
    pod.borrow_mut().update = Some(tabs::SyncUpdate::Finished(Ok(())));
    frame(&ctx, &mut app, vec![]);
    frame(&ctx, &mut app, vec![]);
    assert_eq!(guitar.borrow().starts, 1);
}

#[test]
fn quitting_during_startup_stops_the_running_sync() {
    let StartupRig {
        ctx,
        mut app,
        pod,
        guitar,
        ..
    } = startup_rig_with_fake_downloads();
    assert_eq!(pod.borrow().starts, 1);
    pod.borrow_mut().busy = true;
    pod.borrow_mut().close_blocked = true;
    app.request_close(&ctx);
    for _ in 0..4 {
        frame(&ctx, &mut app, vec![]);
    }
    assert!(!app.permit_close);
    assert_eq!(pod.borrow().cancellations, 1);
    pod.borrow_mut().close_blocked = false;
    frame(&ctx, &mut app, vec![]);
    assert!(app.permit_close);
    assert_eq!(pod.borrow().cancellations, 1);
    assert_eq!(guitar.borrow().starts, 0);
}

#[test]
fn close_during_startup_confirms_running_read_and_waits_for_release() {
    let StartupRig {
        ctx,
        mut app,
        pod,
        guitar,
        ..
    } = startup_rig_with_fake_downloads();
    let pod_id = entries(&app)[0].1;
    let guitar_id = entries(&app)[1].1;
    app.apply_connection_action(Some(connections::Action::EditOffline), &ctx);
    // A queued guitar read never started and can close immediately.
    app.close_tab(guitar_id, &ctx);
    frame(&ctx, &mut app, vec![]);
    assert!(app.tabs.index(guitar_id).is_none());
    assert_eq!(guitar.borrow().starts, 0);
    assert_eq!(guitar.borrow().cancellations, 0);

    pod.borrow_mut().busy = true;
    app.close_tab(pod_id, &ctx);
    assert!(matches!(app.close_request, Some(CloseRequest::ConfirmRead { id }) if id == pod_id));
    frame(&ctx, &mut app, vec![]);
    let prompt = frame(&ctx, &mut app, vec![]);
    assert!(has_label(&prompt.shapes, "Stop and close"));
    click_sync_label(&ctx, &mut app, "Keep reading");
    assert!(app.tabs.index(pod_id).is_some());
    assert_eq!(pod.borrow().cancellations, 0);
    app.close_tab(pod_id, &ctx);
    click_sync_label(&ctx, &mut app, "Stop and close");
    assert_eq!(pod.borrow().cancellations, 1);
    for _ in 0..2 {
        frame(&ctx, &mut app, vec![]);
    }
    assert!(
        app.tabs.index(pod_id).is_some(),
        "read has not reported checked release"
    );
    pod.borrow_mut().busy = false;
    pod.borrow_mut().close_blocked = true;
    pod.borrow_mut().update = Some(tabs::SyncUpdate::Finished(Err("Read cancelled".into())));
    frame(&ctx, &mut app, vec![]);
    assert!(
        app.tabs.index(pod_id).is_some(),
        "tab release is still pending"
    );
    pod.borrow_mut().close_blocked = false;
    frame(&ctx, &mut app, vec![]);
    assert!(app.tabs.index(pod_id).is_none());
}

#[test]
fn cancelling_a_dirty_queued_tab_close_keeps_its_read_queued() {
    let StartupRig {
        ctx,
        mut app,
        pod,
        guitar,
        ..
    } = startup_rig_with_fake_downloads();
    app.apply_connection_action(Some(connections::Action::EditOffline), &ctx);
    let guitar_id = entries(&app)[1].1;
    guitar.borrow_mut().gain = 1;
    app.close_tab(guitar_id, &ctx);
    assert_eq!(app.closing_tab, Some(guitar_id));
    frame(&ctx, &mut app, vec![]);
    click_sync_label(&ctx, &mut app, "Keep test edits");
    assert!(app.tabs.index(guitar_id).is_some());
    assert_eq!(guitar.borrow().cancellations, 0);
    pod.borrow_mut().update = Some(tabs::SyncUpdate::Finished(Ok(())));
    frame(&ctx, &mut app, vec![]);
    frame(&ctx, &mut app, vec![]);
    assert_eq!(guitar.borrow().starts, 1);
}

#[test]
fn confirming_a_dirty_queued_tab_close_cancels_the_unstarted_read() {
    let StartupRig {
        ctx,
        mut app,
        pod,
        guitar,
        ..
    } = startup_rig_with_fake_downloads();
    app.apply_connection_action(Some(connections::Action::EditOffline), &ctx);
    let guitar_id = entries(&app)[1].1;
    guitar.borrow_mut().gain = 1;
    app.close_tab(guitar_id, &ctx);
    assert_eq!(app.closing_tab, Some(guitar_id));
    app.apply_tab_close_result(guitar_id, Some(CloseResult::Ready), &ctx);
    frame(&ctx, &mut app, vec![]);
    assert!(app.tabs.index(guitar_id).is_none());
    pod.borrow_mut().update = Some(tabs::SyncUpdate::Finished(Ok(())));
    frame(&ctx, &mut app, vec![]);
    frame(&ctx, &mut app, vec![]);
    assert_eq!(guitar.borrow().starts, 0);
}

#[test]
fn closing_running_guitar_read_waits_for_its_checked_release() {
    let StartupRig {
        ctx,
        mut app,
        pod,
        guitar,
        ..
    } = startup_rig_with_fake_downloads();
    app.apply_connection_action(Some(connections::Action::EditOffline), &ctx);
    pod.borrow_mut().update = Some(tabs::SyncUpdate::Finished(Ok(())));
    frame(&ctx, &mut app, vec![]);
    frame(&ctx, &mut app, vec![]);
    let guitar_id = entries(&app)[1].1;
    assert_eq!(guitar.borrow().starts, 1);
    app.close_tab(guitar_id, &ctx);
    frame(&ctx, &mut app, vec![]);
    click_sync_label(&ctx, &mut app, "Stop and close");
    assert_eq!(guitar.borrow().cancellations, 1);
    frame(&ctx, &mut app, vec![]);
    assert!(app.tabs.index(guitar_id).is_some());
    guitar.borrow_mut().update = Some(tabs::SyncUpdate::Finished(Err("Read cancelled".into())));
    frame(&ctx, &mut app, vec![]);
    assert!(app.tabs.index(guitar_id).is_none());
}

#[test]
fn closing_local_read_waits_for_the_reader_to_finish() {
    let StartupRig {
        ctx, mut app, pod, ..
    } = completed_startup_rig();
    let pod_id = entries(&app)[0].1;
    pod.borrow_mut().local_read = true;
    pod.borrow_mut().busy = true;
    app.close_tab(pod_id, &ctx);
    frame(&ctx, &mut app, vec![]);
    click_sync_label(&ctx, &mut app, "Stop and close");
    assert_eq!(pod.borrow().cancellations, 1);
    frame(&ctx, &mut app, vec![]);
    assert!(app.tabs.index(pod_id).is_some());
    pod.borrow_mut().local_read = false;
    pod.borrow_mut().busy = false;
    frame(&ctx, &mut app, vec![]);
    assert!(app.tabs.index(pod_id).is_none());
}

#[test]
fn unverified_guitar_without_library_closes_and_stops_follow() {
    let StartupRig {
        ctx,
        mut app,
        source,
        guitar,
        ..
    } = startup_rig_with_fake_downloads();
    app.apply_connection_action(Some(connections::Action::EditOffline), &ctx);
    let (_, guitar_id, tab) = entries(&app)[1];
    let relay = tab.device.key.attachment.clone();
    assert!(tab.verified_attachment().is_some());
    source.finish(relay.clone(), SimulatedGuitar::Silent);
    app.refresh_guitar(&ctx, &relay);
    frame(&ctx, &mut app, vec![]);
    let index = app.tabs.index(guitar_id).unwrap();
    assert!(
        app.tabs.entries[index]
            .device
            .as_ref()
            .unwrap()
            .verified_attachment()
            .is_none()
    );
    app.close_tab(guitar_id, &ctx);
    frame(&ctx, &mut app, vec![]);
    assert!(app.tabs.index(guitar_id).is_none());
    assert_eq!(guitar.borrow().close_calls, 1);
}

#[test]
fn failed_local_read_release_keeps_tab_open() {
    let StartupRig {
        ctx, mut app, pod, ..
    } = completed_startup_rig();
    let pod_id = entries(&app)[0].1;
    pod.borrow_mut().local_read = true;
    pod.borrow_mut().busy = true;
    app.close_tab(pod_id, &ctx);
    frame(&ctx, &mut app, vec![]);
    click_sync_label(&ctx, &mut app, "Stop and close");
    pod.borrow_mut().local_read = false;
    pod.borrow_mut().busy = false;
    pod.borrow_mut().local_cleanup_failed = true;
    frame(&ctx, &mut app, vec![]);
    assert!(app.tabs.index(pod_id).is_some());
    assert!(
        app.shell_error
            .as_deref()
            .is_some_and(|error| error.contains("release failed"))
    );
    app.close_tab(pod_id, &ctx);
    assert!(app.tabs.index(pod_id).is_some());
}

#[test]
fn failed_checked_release_keeps_tab_open_and_reports_failure() {
    let StartupRig {
        ctx, mut app, pod, ..
    } = startup_rig_with_fake_downloads();
    let pod_id = entries(&app)[0].1;
    app.apply_connection_action(Some(connections::Action::EditOffline), &ctx);
    app.close_tab(pod_id, &ctx);
    frame(&ctx, &mut app, vec![]);
    click_sync_label(&ctx, &mut app, "Stop and close");
    pod.borrow_mut().update = Some(tabs::SyncUpdate::CleanupFailed("release failed".into()));
    frame(&ctx, &mut app, vec![]);
    assert!(app.tabs.index(pod_id).is_some());
    assert!(app.close_request.is_none());
    app.close_tab(pod_id, &ctx);
    assert!(app.tabs.index(pod_id).is_some());
    assert!(
        app.shell_error
            .as_deref()
            .is_some_and(|error| error.contains("release failed"))
    );
}

#[test]
fn close_read_decisions_are_recorded_without_private_device_data() {
    use variax_workbench::session_log::{SessionLog, Severity};
    let root = tempfile::tempdir().unwrap();
    let (log, guard) =
        SessionLog::open_lossless_for_test(Some(root.path().join("logs")), Severity::Trace);
    let StartupRig {
        ctx, mut app, pod, ..
    } = startup_rig_with_log(Some(log.clone()));
    let pod_id = entries(&app)[0].1;
    app.apply_connection_action(Some(connections::Action::EditOffline), &ctx);
    app.close_tab(pod_id, &ctx);
    frame(&ctx, &mut app, vec![]);
    click_sync_label(&ctx, &mut app, "Keep reading");
    app.close_tab(pod_id, &ctx);
    frame(&ctx, &mut app, vec![]);
    click_sync_label(&ctx, &mut app, "Stop and close");
    pod.borrow_mut().update = Some(tabs::SyncUpdate::Finished(Err("Read cancelled".into())));
    frame(&ctx, &mut app, vec![]);
    drop(guard);
    let text = fs::read_to_string(log.status().path.unwrap()).unwrap();
    let rows: Vec<serde_json::Value> = text
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    for action in ["cancel_close", "cancel_editor_read"] {
        assert!(
            rows.iter().any(|row| row["action"]["id"] == action),
            "missing {action}: {text}"
        );
    }
    assert!(!text.contains("8-2.1"));
}

#[test]
fn close_after_stopping_read_preserves_the_unsaved_changes_prompt() {
    let StartupRig {
        ctx, mut app, pod, ..
    } = startup_rig_with_fake_downloads();
    let pod_id = entries(&app)[0].1;
    app.apply_connection_action(Some(connections::Action::EditOffline), &ctx);
    pod.borrow_mut().gain = 1;
    app.close_tab(pod_id, &ctx);
    frame(&ctx, &mut app, vec![]);
    let read_prompt = frame(&ctx, &mut app, vec![]);
    assert!(has_label(
        &read_prompt.shapes,
        "Stop reading the library and close this tab?"
    ));
    click_sync_label(&ctx, &mut app, "Stop and close");
    pod.borrow_mut().update = Some(tabs::SyncUpdate::Finished(Err("Read cancelled".into())));
    frame(&ctx, &mut app, vec![]);
    assert_eq!(app.closing_tab, Some(pod_id));
    let title = app.tabs.entries[app.tabs.index(pod_id).unwrap()].title();
    let unsaved_prompt = frame(&ctx, &mut app, vec![]);
    assert!(has_label(
        &unsaved_prompt.shapes,
        &format!("Now resolving (1 of 1): {title}")
    ));
    click_sync_label(&ctx, &mut app, "Keep test edits");
    assert!(app.tabs.index(pod_id).is_some());
    assert_eq!(pod.borrow().gain, 1);
}

#[test]
fn first_guitar_verified_after_opening_the_startup_pod_syncs_and_reuses_its_library_on_return() {
    use tabs::SyncUpdate::Finished;

    let (ctx, mut app, source) = fixture();
    app.startup_connection = true;
    source.usb(true, false);
    tick(&ctx, &mut app);
    let relay = app.detection.as_ref().unwrap().attachment_key("8-2.1");
    let pod = Rc::new(RefCell::new(FakeSync::default()));
    app.tabs.entries[0].editor = Box::new(SyncEditor {
        state: pod.clone(),
        total: 128.try_into().unwrap(),
        consent: false,
    });
    source.finish(relay.clone(), SimulatedGuitar::Silent);
    tick(&ctx, &mut app);
    assert_eq!(pod.borrow().starts, 1);

    // Presence has prompted identification, but no guitar row exists yet.
    source.notice(&relay, SimulatedNotice::Connected);
    tick(&ctx, &mut app);
    assert_eq!(entries(&app).len(), 1);
    pod.borrow_mut().update = Some(Finished(Ok(())));
    click_sync_label(&ctx, &mut app, "PODxt Live Connected");
    assert!(!app.startup_connection);
    assert_eq!(app.tabs.active, Some(entries(&app)[0].1));

    let guitar_read = |app: &mut Workbench| {
        source.guitar(relay.clone());
        // Use normal discovery, and inject the fake reader before polling
        // sync so it sees the first admission decision for this attachment.
        app.next_detection = Instant::now();
        app.poll_detection(&ctx);
        let guitar = Rc::new(RefCell::new(FakeSync::default()));
        let entry = app
            .tabs
            .entries
            .iter_mut()
            .find(|entry| entry.family.info().id == "variax")
            .unwrap();
        entry.editor = Box::new(SyncEditor {
            state: guitar.clone(),
            total: 60.try_into().unwrap(),
            consent: true,
        });
        guitar
    };
    let guitar = guitar_read(&mut app);
    let downloading = frame(&ctx, &mut app, vec![]);
    assert_eq!(guitar.borrow().starts, 1);
    assert!(!has_label(
        &downloading.shapes,
        "Temporarily switch presets?"
    ));

    guitar.borrow_mut().update = Some(Finished(Ok(())));
    frame(&ctx, &mut app, vec![]);
    source.notice(&relay, SimulatedNotice::Disconnected);
    tick(&ctx, &mut app);
    source.notice(&relay, SimulatedNotice::Connected);
    source.guitar(relay);
    tick(&ctx, &mut app);
    let returned = frame(&ctx, &mut app, vec![]);
    assert!(!has_label(&returned.shapes, "Reconnected after disconnect"));
    assert!(!has_label(
        &returned.shapes,
        "Earlier session library · source guitar unverified"
    ));
    assert!(!has_label(
        &returned.shapes,
        "To read the current guitar, choose Download from guitar… in Guitar actions."
    ));
    assert_eq!(guitar.borrow().starts, 1);
    assert_eq!(pod.borrow().starts, 1);
}

#[cfg(feature = "usb")]
fn startup_with_pod_and_no_guitar(
    preferences: Option<PathBuf>,
) -> (
    egui::Context,
    Workbench,
    FakePresence,
    Rc<RefCell<FakeSync>>,
) {
    let (ctx, mut app, source) = fixture();
    app.defaults.preferences = preferences;
    app.startup_connection = true;
    source.usb(true, false);
    tick(&ctx, &mut app);
    let relay = app.detection.as_ref().unwrap().attachment_key("8-2.1");
    let pod = Rc::new(RefCell::new(FakeSync::default()));
    app.tabs.entries[0].editor = Box::new(SyncEditor {
        state: pod.clone(),
        total: 128.try_into().unwrap(),
        consent: false,
    });
    source.finish(relay, SimulatedGuitar::Silent);
    tick(&ctx, &mut app);
    assert_eq!(pod.borrow().starts, 1);
    pod.borrow_mut().update = Some(tabs::SyncUpdate::Finished(Ok(())));
    click_sync_label(&ctx, &mut app, "PODxt Live Connected");
    assert!(!app.startup_connection);
    app.connections.dismiss();
    let closed = frame(&ctx, &mut app, vec![]);
    assert!(!has_label(&closed.shapes, "Device connections"));
    (ctx, app, source, pod)
}

#[cfg(feature = "usb")]
fn enable_frame_guitar_reader(ctx: &egui::Context) {
    ctx.data_mut(|data| data.insert_temp(egui::Id::new("test-shell-variax-download"), true));
}

#[cfg(feature = "usb")]
#[test]
fn startup_guitar_frames_show_only_the_final_unique_or_unslotted_model() {
    struct ReleaseOnDrop;
    impl Drop for ReleaseOnDrop {
        fn drop(&mut self) {
            VariaxEditor::test_release_held_startup();
        }
    }

    for unique in [true, false] {
        VariaxEditor::test_reset_held_startup();
        let _release = ReleaseOnDrop;
        let StartupRig {
            ctx, mut app, pod, ..
        } = startup_rig_with_fake_downloads();
        ctx.data_mut(|data| {
            data.insert_temp(
                egui::Id::new("test-held-startup-frame"),
                if unique { 1_u8 } else { 2_u8 },
            )
        });
        let guitar_id = entries(&app)
            .into_iter()
            .find(|(family, _, _)| *family == "variax")
            .unwrap()
            .1;
        let index = app.tabs.index(guitar_id).unwrap();
        app.tabs.entries[index].editor = app.tabs.entries[index]
            .family
            .open(&app.defaults, tabs::TabSource::New)
            .unwrap();
        app.variax_mut().test_empty_device_editor();
        pod.borrow_mut().update = Some(tabs::SyncUpdate::Finished(Ok(())));
        app.apply_connection_action(Some(connections::Action::EditOffline), &ctx);
        app.tabs.active = Some(guitar_id);
        app.connections.dismiss();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let output = frame(&ctx, &mut app, vec![]);
            assert!(!has_label(&output.shapes, "Edited model"));
            assert!(!has_label(&output.shapes, "Model"));
            assert!(!has_label(&output.shapes, "Author"));
            assert!(!has_label(&output.shapes, "Body type"));
            assert!(app.variax().test_bank_slot_rects().is_empty());
            if has_label(&output.shapes, "Reading guitar library · 17/60") {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "the held startup read did not begin"
            );
            std::thread::yield_now();
        }
        // Keep painting while the fake transport is held, before publishing anything.
        for _ in 0..3 {
            let held = frame(&ctx, &mut app, vec![]);
            assert!(has_label(&held.shapes, "Reading guitar library · 17/60"));
            assert!(!has_label(&held.shapes, "Edited model"));
            assert!(!has_label(&held.shapes, "Model"));
            assert!(!has_label(&held.shapes, "Body type"));
            assert!(app.variax().test_bank_slot_rects().is_empty());
        }
        VariaxEditor::test_release_held_startup();
        let mut rendered = Vec::new();
        loop {
            let output = frame(&ctx, &mut app, vec![]);
            let slots = app.variax().test_bank_slot_rects();
            if !slots.is_empty() {
                let selected: Vec<_> = slots.iter().filter_map(|(slot, rect)| {
                    output.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Rect(painted) if painted.rect == *rect && painted.fill == egui::Color32::from_rgb(60, 39, 18))).then_some(*slot)
                }).collect();
                assert!(
                    has_label(&output.shapes, "Edited model"),
                    "texts: {:?}",
                    output
                        .shapes
                        .iter()
                        .filter_map(|shape| match &shape.shape {
                            egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                            _ => None,
                        })
                        .collect::<Vec<_>>()
                );
                assert!(has_label(&output.shapes, "Model"));
                assert!(has_label(&output.shapes, "Author"));
                assert!(has_label(&output.shapes, "Body type"));
                if unique {
                    assert_eq!(selected, [4]);
                    assert!(!has_label(
                        &output.shapes,
                        "Move the selector to identify a slot."
                    ));
                } else {
                    assert!(selected.is_empty());
                    assert!(has_label(&output.shapes, "Editing bank: Chime · edited"));
                    assert!(has_label(
                        &output.shapes,
                        "Move the selector to identify a slot."
                    ));
                }
                rendered.push(selected);
                if rendered.len() == 3 {
                    break;
                }
            } else {
                assert!(!has_label(&output.shapes, "Edited model"));
                assert!(!has_label(&output.shapes, "Model"));
                assert!(!has_label(&output.shapes, "Body type"));
            }
            assert!(Instant::now() < deadline, "the final editor did not paint");
            std::thread::yield_now();
        }
        assert!(rendered.windows(2).all(|pair| pair[0] == pair[1]));
    }
}

#[cfg(feature = "usb")]
fn finish_frame_guitar_download(ctx: &egui::Context, app: &mut Workbench) {
    let id = app.test_editor_id::<VariaxEditor>();
    let deadline = Instant::now() + Duration::from_secs(5);
    while !app.tabs.entries[app.tabs.index(id).unwrap()].has_session_library() {
        assert!(Instant::now() < deadline, "no completed guitar download");
        std::thread::yield_now();
        frame(ctx, app, vec![]);
    }
}

#[cfg(feature = "usb")]
#[test]
fn offline_entry_allows_real_variax_editor_to_publish_after_pod_sync() {
    for pod_finished in [false, true] {
        let StartupRig {
            ctx, mut app, pod, ..
        } = startup_rig_with_fake_downloads();
        enable_frame_guitar_reader(&ctx);
        let entry = &mut app.tabs.entries[1];
        entry.editor = entry
            .family
            .open(&app.defaults, tabs::TabSource::New)
            .unwrap();
        if pod_finished {
            pod.borrow_mut().update = Some(tabs::SyncUpdate::Finished(Ok(())));
            frame(&ctx, &mut app, vec![]);
            frame(&ctx, &mut app, vec![]);
        }
        app.apply_connection_action(Some(connections::Action::EditOffline), &ctx);
        if !pod_finished {
            pod.borrow_mut().update = Some(tabs::SyncUpdate::Finished(Ok(())));
            frame(&ctx, &mut app, vec![]);
        }
        finish_frame_guitar_download(&ctx, &mut app);
        assert_eq!(pod.borrow().cancellations, 0);
        #[cfg(target_os = "linux")]
        {
            let guitar_tab = app.test_editor_id::<VariaxEditor>();
            app.tabs.active = Some(guitar_tab);
            app.variax_mut().use_fake_follow_for_shell_test();
            frame(&ctx, &mut app, vec![]);
            assert!(app.variax().fake_follow_is_enabled());
        }
    }
}

#[cfg(feature = "usb")]
#[test]
fn pod_only_startup_hides_optional_guitar_during_rechecks() {
    let (ctx, mut app, source, _) = startup_with_pod_and_no_guitar(None);
    let relay = app.detection.as_ref().unwrap().attachment_key("8-2.1");
    for _ in 0..3 {
        let quiet = frame(&ctx, &mut app, vec![]);
        assert!(!has_label(&quiet.shapes, "Retry guitar connection"));
        assert!(!has_label(&quiet.shapes, "Guitar: no guitar answered"));
        assert!(!has_label(&quiet.shapes, "Guitar: checking…"));
        let before = source.0.borrow().completed.len();
        source.finish(relay.clone(), SimulatedGuitar::Silent);
        app.detection
            .as_mut()
            .unwrap()
            .make_linux_guitar_poll_due(&relay);
        tick(&ctx, &mut app);
        assert_eq!(source.0.borrow().completed.len(), before + 1);
        assert_eq!(entries(&app)[0].2.device.guitar_status, None);
        assert!(!entries(&app)[0].2.device.refresh_guitar);
    }
    click_sync_label(&ctx, &mut app, "Home");
    let home = frame(&ctx, &mut app, vec![]);
    assert!(has_label(&home.shapes, "Open live editor"));
    assert!(!has_label(&home.shapes, "Retry guitar connection"));
}

#[cfg(feature = "usb")]
#[test]
fn retry_verifying_the_first_guitar_after_startup_closes_downloads_automatically() {
    let (ctx, mut app, source, pod) = startup_with_pod_and_no_guitar(None);
    let relay = app.detection.as_ref().unwrap().attachment_key("8-2.1");
    let pod_tab = app.tabs.active;
    enable_frame_guitar_reader(&ctx);

    app.refresh_guitar(&ctx, &relay);
    source.guitar(relay);
    tick(&ctx, &mut app);
    assert_eq!(
        source.0.borrow().completed.last().unwrap().kind,
        super::super::detection::SimulatedJobKind::RefreshGuitar
    );
    finish_frame_guitar_download(&ctx, &mut app);
    let completed = frame(&ctx, &mut app, vec![]);
    assert!(has_label(&completed.shapes, "Variax 300/600 Connected"));
    assert!(has_label(&completed.shapes, "Model Sync Complete"));
    assert!(!has_label(&completed.shapes, "Download"));
    assert_eq!(app.tabs.active, pod_tab);
    assert_eq!(pod.borrow().starts, 1);
}

#[test]
fn user_retry_keeps_public_error_and_links_successful_recovery() {
    use tabs::SyncUpdate::Finished;
    use variax_workbench::session_log::{SessionLog, Severity};
    for level in [Severity::Trace, Severity::Error] {
        let folder = tempfile::tempdir().unwrap();
        let (log, guard) =
            SessionLog::open_lossless_for_test(Some(folder.path().to_owned()), level);
        let StartupRig {
            ctx,
            mut app,
            pod,
            guitar,
            ..
        } = startup_rig_with_log(Some(log.clone()));
        pod.borrow_mut().update = Some(Finished(Ok(())));
        frame(&ctx, &mut app, vec![]);
        frame(&ctx, &mut app, vec![]);
        guitar.borrow_mut().update = Some(Finished(Err("private failure marker".into())));
        frame(&ctx, &mut app, vec![]);
        let attachment = app
            .connection_inventory
            .attachment_for_test("8-2.1", "variax");
        app.connection_sync_action(connections::Action::Retry(attachment), &ctx);
        frame(&ctx, &mut app, vec![]);
        assert_eq!(guitar.borrow().starts, 2);
        guitar.borrow_mut().update = Some(Finished(Ok(())));
        frame(&ctx, &mut app, vec![]);
        drop(app);
        drop(guard);
        let text = fs::read_to_string(log.status().path.unwrap()).unwrap();
        let rows = connection_records(&text);
        let error = rows
            .iter()
            .find(|row| {
                row["stage"] == "sweep" && row["outcome"] == "failed" && row["severity"] == "ERROR"
            })
            .unwrap();
        let recovered = rows
            .iter()
            .find(|row| row["outcome"] == "recovered" && row["recovers"] == error["operation"])
            .unwrap();
        assert_eq!(recovered["severity"], "INFO");
        if level == Severity::Trace {
            assert!(rows.iter().any(|row| row["outcome"] == "retry_scheduled"
                && row["reason"] == "user_retry"
                && row["caused_by"] == error["operation"]));
        }
        assert!(!text.contains("private failure marker"));
        assert!(!text.contains("8-2.1"));
    }
}

#[cfg(all(feature = "usb", target_os = "linux"))]
#[test]
fn manual_guitar_retry_waits_for_a_timed_checks_checked_release() {
    use super::super::detection::variax_companion::{Completed, Operation as Mode};
    use line6_devices::{
        device_lock::FollowDeviceLock,
        session::{Boundary, RouteClass, Stage, observe_boundary},
    };
    use std::sync::{Arc, mpsc};
    use variax_workbench::session_log::{Endpoint, Operation, SessionLog, Severity};

    const CHILD: &str = "VARIAX_TEST_RETRY_BEHIND_CHECK";
    const WAIT: Duration = Duration::from_secs(5);
    let Some(runtime) = std::env::var_os(CHILD) else {
        let runtime = tempfile::tempdir().unwrap();
        let (_, module) = module_path!().split_once("::").unwrap();
        let exact =
            format!("{module}::manual_guitar_retry_waits_for_a_timed_checks_checked_release");
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &exact])
            .env(CHILD, runtime.path())
            .env("XDG_RUNTIME_DIR", runtime.path())
            .output()
            .unwrap();
        assert!(
            child.status.success() && String::from_utf8_lossy(&child.stdout).contains("1 passed"),
            "{}\n{}",
            String::from_utf8_lossy(&child.stdout),
            String::from_utf8_lossy(&child.stderr)
        );
        return;
    };
    assert_eq!(Some(runtime.clone()), std::env::var_os("XDG_RUNTIME_DIR"));
    let (log, guard) = SessionLog::open_lossless_for_test(
        Some(PathBuf::from(runtime).join("trace")),
        Severity::Trace,
    );
    let StartupRig {
        ctx,
        mut app,
        pod,
        guitar,
        ..
    } = startup_rig_with_log(Some(log.clone()));
    pod.borrow_mut().update = Some(tabs::SyncUpdate::Finished(Ok(())));
    frame(&ctx, &mut app, vec![]);
    frame(&ctx, &mut app, vec![]);
    guitar.borrow_mut().update = Some(tabs::SyncUpdate::Finished(
        Err("Fixture read failed".into()),
    ));
    assert!(has_label(&frame(&ctx, &mut app, vec![]).shapes, "Retry"));

    let (_, guitar_tab, guitar_device) = entries(&app)[1];
    let parent = guitar_device.device.key.attachment.clone();
    let index = app.tabs.index(guitar_tab).unwrap();
    let entry = &mut app.tabs.entries[index];
    entry.editor = entry
        .family
        .open(&app.defaults, tabs::TabSource::New)
        .unwrap();
    enable_frame_guitar_reader(&ctx);
    let companion = app
        .detection
        .as_ref()
        .unwrap()
        .variax_companion_for_test(&parent);
    let lease = FollowDeviceLock::acquire_passive().unwrap();
    let trace = Operation::with_log(&log, Endpoint::Variax);
    let trace_id = serde_json::to_value(trace.id()).unwrap();

    let deadline = Instant::now() + WAIT;
    std::thread::scope(|scope| {
        let worker =
            scope.spawn(|| companion.serve(&parent, lease.rig(), &|| Instant::now() >= deadline));
        while !companion.owns(&parent) {
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        let (ready, started) = mpsc::channel();
        let (allow_release, release) = mpsc::channel();
        let timed = companion
            .submit(
                &parent,
                None,
                Mode::TimedCheck(variax_workbench::session_log::TimedCheckPurpose::VariaxIdentity),
                Arc::default(),
                Some(trace.clone()),
                move |_, _, stop| {
                    trace.observe_device(|| {
                        let result: Result<(), String> = observe_boundary(
                            RouteClass::LinuxVariaxViaPodxtUsb,
                            Stage::Boundary(Boundary::UsbDriverAttach),
                            || {
                                ready.send(()).unwrap();
                                release.recv_timeout(WAIT).unwrap();
                                assert!(
                                    !stop(),
                                    "Retry cancelled the check instead of waiting for release"
                                );
                                Ok(())
                            },
                        );
                        result.unwrap();
                    });
                    Completed {
                        result: (),
                        cleanup_failed: false,
                        retired_diagnostic: false,
                    }
                },
            )
            .unwrap()
            .unwrap();
        started.recv_timeout(WAIT).unwrap();

        let attachment = app
            .connection_inventory
            .attachment_for_test("8-2.1", "variax");
        app.connection_sync_action(connections::Action::Retry(attachment), &ctx);
        let queued = frame(&ctx, &mut app, vec![]);
        assert!(has_label(
            &queued.shapes,
            "Waiting to sync · the PODxt Live connection"
        ));
        assert!(!has_label(&queued.shapes, "Sync failed"));
        assert!(companion.fixture_sweeps().is_empty());
        while !companion.fixture_has_queued_sweep() {
            assert!(
                Instant::now() < deadline,
                "Retry did not enter the interface queue"
            );
            std::thread::yield_now();
        }

        allow_release.send(()).unwrap();
        timed.recv_timeout(WAIT).unwrap();
        finish_frame_guitar_download(&ctx, &mut app);
        assert!(app.connections.is_complete(attachment));
        assert_eq!(companion.fixture_sweeps(), [(1, 60, 12)]);
        companion.stop();
        worker.join().unwrap().unwrap();
    });

    drop(guard);
    let text = fs::read_to_string(log.status().path.unwrap()).unwrap();
    let records: Vec<serde_json::Value> = text
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let retry = records
        .iter()
        .position(|record| {
            record["action"]["id"] == "retry_download" && record["disposition"] == "queued"
        })
        .unwrap();
    let (waiting, sweep) = records
        .iter()
        .enumerate()
        .find(|(_, record)| {
            record["category"] == "route_use"
                && record["resource"] == "native_link"
                && record["state"] == "waiting"
                && record["holder_operation"] == trace_id
        })
        .unwrap();
    let release = records
        .iter()
        .position(|record| {
            record["operation"] == trace_id
                && record["category"] == "route_use"
                && record["state"] == "released"
        })
        .unwrap();
    let acquired = records
        .iter()
        .position(|record| {
            record["operation"] == sweep["operation"]
                && record["category"] == "route_use"
                && record["state"] == "acquired"
        })
        .unwrap();
    assert!(retry < waiting && waiting < release && release < acquired);
    let identity = records
        .iter()
        .position(|record| {
            record["observation"]["request"] == "VariaxIdentity"
                && record["observation"]["outcome"] == "Sent"
        })
        .unwrap();
    assert!(acquired < identity);
    assert!(
        records[identity..]
            .iter()
            .any(|record| record["category"] == "connection_card"
                && record["operation"] == sweep["operation"]
                && record["status"] == "sync_complete")
    );
    assert!(
        records[identity..]
            .iter()
            .any(|record| record["outcome"] == "fresh_library" && record["endpoint"] == "variax")
    );
}

#[cfg(feature = "usb")]
#[test]
fn verified_binding_does_not_replace_guitar_proof_lost_by_follow() {
    use super::super::detection::SimulatedJobKind::{PollLinuxBinding, PollLinuxGuitar};
    use super::super::tabs::DeviceEvent;
    use line6_devices::family::variax::FollowIdentityMiss;
    use variax_workbench::session_log::{Endpoint, SessionLog, Severity};

    let folder = tempfile::tempdir().unwrap();
    let (log, guard) =
        SessionLog::open_lossless_for_test(Some(folder.path().into()), Severity::Trace);
    let StartupRig {
        ctx,
        mut app,
        source,
        pod,
        guitar,
    } = startup_rig_with_log(Some(log.clone()));
    pod.borrow_mut().update = Some(tabs::SyncUpdate::Finished(Ok(())));
    frame(&ctx, &mut app, vec![]);
    frame(&ctx, &mut app, vec![]);
    guitar.borrow_mut().update = Some(tabs::SyncUpdate::Finished(Err(
        "Stale guitar download".into()
    )));
    let failed = frame(&ctx, &mut app, vec![]);
    assert!(has_label(&failed.shapes, "Sync failed"));

    let (_, tab, device) = entries(&app)[1];
    let key = device.device.key.clone();
    let parent = key.attachment.clone();
    let due = |app: &mut Workbench| {
        app.detection
            .as_mut()
            .unwrap()
            .make_linux_guitar_poll_due(&parent);
        tick(&ctx, app);
    };
    source
        .0
        .borrow_mut()
        .results
        .insert(parent.clone(), SimulatedOutcome::BindingObserved);
    due(&mut app);
    assert_eq!(
        source.0.borrow().completed.last().unwrap().kind,
        PollLinuxBinding
    );
    assert!(entries(&app)[1].2.verified_attachment().is_some());

    // A real Follow worker reports this only after its identity attempt
    // and checked release have finished. The binding can still be healthy.
    let trace = variax_workbench::session_log::Operation::with_log(&log, Endpoint::Variax);
    let before_miss = Instant::now();
    app.apply_device_event(
        tab,
        DeviceEvent::FollowIdentityMiss(key.clone(), FollowIdentityMiss::Silent, trace),
    );
    let lost = frame(&ctx, &mut app, vec![]);
    assert!(has_label(&lost.shapes, "Connection temporarily unverified"));
    assert!(!has_label(&lost.shapes, "Sync failed"));
    assert!(entries(&app)[1].2.verified_attachment().is_none());

    let interval = Duration::from_secs(3);
    let early = before_miss + interval - Duration::from_millis(1);
    let mut retry_at = Instant::now() + interval;
    let refresh = |app: &mut Workbench, now| {
        app.detection
            .as_mut()
            .unwrap()
            .refresh_at(Scan::Automatic, registry::DEVICE_PROFILES, now)
            .unwrap()
    };
    for early in [early, retry_at + interval - Duration::from_millis(1)] {
        let completed = source.0.borrow().completed.len();
        source.finish(parent.clone(), SimulatedGuitar::Silent);
        refresh(&mut app, early);
        assert_eq!(source.0.borrow().completed.len(), completed);
        let devices = refresh(&mut app, retry_at);
        assert_eq!(source.0.borrow().completed.len(), completed + 1);
        assert_eq!(devices[1].support, DeviceSupport::PresenceUncertain);
        assert!(
            devices[0]
                .guitar_status
                .as_deref()
                .unwrap()
                .contains("checking again")
        );
        assert_eq!(
            source.0.borrow().completed.last().unwrap().kind,
            PollLinuxGuitar
        );
        retry_at += interval;
    }

    source.guitar(parent.clone());
    refresh(&mut app, retry_at);
    tick(&ctx, &mut app);
    let restored = frame(&ctx, &mut app, vec![]);
    assert_eq!(entries(&app)[1].2.device.key, key);
    assert!(entries(&app)[1].2.verified_attachment().is_some());
    assert!(!has_label(
        &restored.shapes,
        "Connection temporarily unverified"
    ));
    assert!(!has_label(&restored.shapes, "Sync failed"));
    assert!(!has_label(&restored.shapes, "Stale guitar download"));
    assert_eq!(guitar.borrow().starts, 1);

    drop(guard);
    let text = fs::read_to_string(log.status().path.unwrap()).unwrap();
    let timed: Vec<serde_json::Value> = text
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .filter(|record: &serde_json::Value| record["category"] == "timed_check")
        .collect();
    assert_eq!(timed.len(), 8);
    for (records, (purpose, outcome)) in timed.as_chunks::<2>().0.iter().zip([
        ("attachment_presence", "verified"),
        ("variax_identity", "unverified"),
        ("variax_identity", "unverified"),
        ("variax_identity", "verified"),
    ]) {
        assert!(records.iter().all(|record| record["purpose"] == purpose));
        assert_eq!(records[0]["outcome"], "started");
        assert_eq!(records[1]["outcome"], outcome);
        assert_eq!(records[0]["operation"], records[1]["operation"]);
    }
    let records = connection_records(&text);
    let binding = records
        .iter()
        .position(|r| {
            r["stage"] == "verification"
                && r["reason"] == "timed_check"
                && r["outcome"] == "observed"
        })
        .unwrap();
    let loss = records
        .iter()
        .position(|r| r["stage"] == "follow" && r["reason"] == "identity_silent")
        .unwrap();
    let recovery = records
        .iter()
        .enumerate()
        .skip(loss + 1)
        .find(|(_, r)| {
            r["stage"] == "verification" && r["endpoint"] == "variax" && r["outcome"] == "verified"
        })
        .unwrap()
        .0;
    assert!(binding < loss && loss < recovery);
    assert_eq!(records[binding]["route"], "linux_variax_via_podxt_usb");
    assert!(!text.contains("Stale guitar download"));
}

#[cfg(feature = "usb")]
#[test]
fn linux_watcher_downloads_once_then_reuses_the_library_on_vdi_and_usb_return() {
    use super::super::detection::SimulatedJobKind::{Initial, PollLinuxGuitar};
    // This Workbench instance uses the prior launch's preferences and has
    // an old, valid automatic snapshot on disk.
    let disk = tempfile::tempdir().unwrap();
    let snapshots = disk.path().join("variax-library-snapshots/backups");
    std::fs::create_dir_all(&snapshots).unwrap();
    let previous = snapshots.join("download-30-0-old.vwb");
    let old = variax_workbench::bundle::BundleFile::new_default_bundle().unwrap();
    std::fs::write(&previous, old.as_bytes()).unwrap();
    let (ctx, mut app, source, pod) =
        startup_with_pod_and_no_guitar(Some(disk.path().join("editor-preferences.txt")));
    let relay = app.detection.as_ref().unwrap().attachment_key("8-2.1");
    let pod_tab = app.tabs.active.unwrap();
    enable_frame_guitar_reader(&ctx);
    let due = |app: &mut Workbench, key: &AttachmentKey| {
        app.detection
            .as_mut()
            .unwrap()
            .make_linux_guitar_poll_due(key);
    };

    // Busy shared route is not physical evidence. A normal frame retries later.
    source
        .0
        .borrow_mut()
        .results
        .insert(relay.clone(), SimulatedOutcome::Deferred);
    due(&mut app, &relay);
    tick(&ctx, &mut app);
    assert_eq!(entries(&app).len(), 1);
    assert_eq!(
        source.0.borrow().completed.last().unwrap().kind,
        PollLinuxGuitar
    );
    assert_eq!(entries(&app)[0].2.device.key.attachment, relay);

    // No VDI notice. Only the bounded identity exchange establishes proof.
    source.guitar(relay.clone());
    tick(&ctx, &mut app);
    assert_eq!(entries(&app).len(), 1, "busy retry ignored its cadence");
    due(&mut app, &relay);
    tick(&ctx, &mut app);
    finish_frame_guitar_download(&ctx, &mut app);
    let guitar_tab = app.test_editor_id::<VariaxEditor>();
    let original = entries(&app)[1].2.device.key.clone();
    assert_eq!(app.tabs.active, Some(pod_tab));
    assert!(has_label(
        &frame(&ctx, &mut app, vec![]).shapes,
        "Model Sync Complete"
    ));

    // A late notice cannot queue another identity or interfere with the read.
    let checks = source.0.borrow().completed.len();
    source.notice(&relay, SimulatedNotice::Connected);
    source.guitar(relay.clone());
    tick(&ctx, &mut app);
    assert_eq!(source.0.borrow().completed.len(), checks);
    source.0.borrow_mut().results.clear();

    app.tabs.active = Some(guitar_tab);
    assert_eq!(std::fs::read_dir(&snapshots).unwrap().count(), 1);
    assert_eq!(std::fs::read(&previous).unwrap(), old.as_bytes());
    let original_name = app.variax().document.as_ref().unwrap().preset().name();
    let original_name = original_name.to_string();
    app.variax_mut().change(|preset| preset.rename("Kept edit"));
    let selected = app.variax().document.as_ref().unwrap().selection();
    app.connections.dismiss();

    source.finish(relay.clone(), SimulatedGuitar::Silent);
    due(&mut app, &relay);
    tick(&ctx, &mut app);
    assert_eq!(entries(&app)[1].2.device.key, original);
    assert_eq!(
        entries(&app)[1].2.device.support,
        DeviceSupport::PresenceUncertain
    );
    assert_eq!(entries(&app)[0].2.connection, Connection::Present);
    assert!(!has_label(
        &frame(&ctx, &mut app, vec![]).shapes,
        "Device connections"
    ));

    source.guitar(relay.clone());
    due(&mut app, &relay);
    tick(&ctx, &mut app);
    assert_eq!(entries(&app)[1].2.device.key, original);
    assert!(entries(&app)[1].2.verified_attachment().is_some());
    assert!(!app.variax().is_reading());
    app.tabs.active = None;
    let reverified = frame(&ctx, &mut app, vec![]);
    app.tabs.active = Some(guitar_tab);
    assert!(has_label(&reverified.shapes, "Model Sync Complete"));
    assert!(!has_label(
        &reverified.shapes,
        "Earlier session library · source guitar unverified"
    ));

    source.notice(&relay, SimulatedNotice::Disconnected);
    tick(&ctx, &mut app);
    assert_eq!(entries(&app)[1].2.connection, Connection::Disconnected);
    assert!(has_label(
        &frame(&ctx, &mut app, vec![]).shapes,
        "Disconnected"
    ));

    source.notice(&relay, SimulatedNotice::Connected);
    source.guitar(relay.clone());
    tick(&ctx, &mut app);
    let returned = frame(&ctx, &mut app, vec![]);
    assert!(!has_label(&returned.shapes, "Reconnected after disconnect"));
    assert!(!has_label(
        &returned.shapes,
        "Earlier session library · source guitar unverified"
    ));
    assert!(!has_label(
        &returned.shapes,
        "To read the current guitar, choose Download from guitar… in Guitar actions."
    ));
    assert!(!app.variax().is_reading());
    assert_ne!(entries(&app)[1].2.device.key, original);

    source.finish(relay.clone(), SimulatedGuitar::CleanupFailed);
    due(&mut app, &relay);
    tick(&ctx, &mut app);
    assert_eq!(
        entries(&app)[1].2.device.support,
        DeviceSupport::GuitarControlBlocked
    );
    assert!(entries(&app)[1].2.verified_attachment().is_none());
    assert!(
        entries(&app)[0]
            .2
            .device
            .guitar_status
            .as_deref()
            .unwrap()
            .contains("cleanup failed")
    );

    // The independent fixture is already verified by the time USB is removed.
    source.usb_paths(&["8-2.1", "8-4"], false);
    tick(&ctx, &mut app);
    let independent = app.detection.as_ref().unwrap().attachment_key("8-4");
    let other = Rc::new(RefCell::new(FakeSync::default()));
    app.tabs.entries[2].editor = Box::new(SyncEditor {
        state: other.clone(),
        total: 128.try_into().unwrap(),
        consent: false,
    });
    source.finish(independent.clone(), SimulatedGuitar::Silent);
    tick(&ctx, &mut app);
    other.borrow_mut().update = Some(tabs::SyncUpdate::Finished(Ok(())));
    frame(&ctx, &mut app, vec![]);
    assert_eq!(other.borrow().starts, 1);

    source.usb_paths(&["8-4"], false);
    tick(&ctx, &mut app);
    assert_eq!(entries(&app)[0].2.connection, Connection::Disconnected);
    assert_eq!(entries(&app)[1].2.connection, Connection::Disconnected);
    assert_eq!(entries(&app)[2].2.connection, Connection::Present);
    assert_eq!(entries(&app)[2].2.device.key.attachment, independent);
    source.0.borrow_mut().addresses.insert("8-2.1".into(), 11);
    source.usb_paths(&["8-2.1", "8-4"], false);
    tick(&ctx, &mut app);
    let replacement = app.detection.as_ref().unwrap().attachment_key("8-2.1");
    assert_ne!(replacement, relay);
    assert_eq!(replacement.usb_location(), Some(("8-2.1", 11)));
    assert_eq!(entries(&app)[0].2.connection, Connection::Disconnected);
    source.guitar(relay); // stale reply on the unplugged attachment
    tick(&ctx, &mut app);
    assert_eq!(entries(&app)[1].2.connection, Connection::Disconnected);
    source.guitar(replacement.clone());
    tick(&ctx, &mut app);
    assert_eq!(source.0.borrow().completed.last().unwrap().kind, Initial);
    assert_eq!(entries(&app).len(), 3);
    assert_eq!(entries(&app)[0].1, pod_tab);
    assert_eq!(entries(&app)[1].1, guitar_tab);
    assert_eq!(entries(&app)[0].2.device.key.attachment, replacement);
    assert_eq!(entries(&app)[1].2.device.key.attachment, replacement);
    assert_eq!(entries(&app)[2].2.device.key.attachment, independent);
    assert_eq!(pod.borrow().starts, 1);
    assert_eq!(other.borrow().starts, 1);
    assert_eq!(app.tabs.active, Some(guitar_tab));
    assert!(!app.variax().is_reading());
    assert_eq!(
        app.variax().document.as_ref().unwrap().selection(),
        selected
    );
    assert_eq!(
        app.variax().document.as_ref().unwrap().preset().name(),
        "Kept edit"
    );
    assert!(app.variax().dirty());
    let guitar_index = app.tabs.index(guitar_tab).unwrap();
    app.tabs.entries[guitar_index].editor.undo();
    assert_eq!(
        app.variax().document.as_ref().unwrap().preset().name(),
        original_name
    );

    assert!(matches!(
        app.tabs.entries[guitar_index]
            .editor
            .connection_sync_admission(true),
        tabs::SyncAdmission::Complete
    ));
    assert!(!has_label(
        &frame(&ctx, &mut app, vec![]).shapes,
        "Earlier session library · source guitar unverified"
    ));
}

#[cfg(all(feature = "usb", target_os = "linux"))]
#[test]
fn usb_replug_preserves_follow_and_selects_the_first_delivered_guitar_notice() {
    use line6_devices::family::variax::Preset;
    use variax_workbench::session_patch::SessionCopies;
    let temp = tempfile::tempdir().unwrap();
    let (ctx, mut app, source, pod) =
        startup_with_pod_and_no_guitar(Some(temp.path().join("preferences")));
    let old_relay = app.detection.as_ref().unwrap().attachment_key("8-2.1");
    enable_frame_guitar_reader(&ctx);
    source.guitar(old_relay.clone());
    app.detection
        .as_mut()
        .unwrap()
        .make_linux_guitar_poll_due(&old_relay);
    tick(&ctx, &mut app);
    finish_frame_guitar_download(&ctx, &mut app);
    let guitar_tab = app.test_editor_id::<VariaxEditor>();
    app.tabs.active = Some(guitar_tab);
    app.connections.dismiss();
    app.variax_mut().test_open_download_and_enable_follow();
    let original = app.variax().document.as_ref().unwrap().selection().unwrap();
    app.variax_mut()
        .change(|preset| preset.rename("Local edit"));
    assert_eq!(
        app.variax().document.as_ref().unwrap().preset().name(),
        "Local edit"
    );
    source.usb(false, false);
    tick(&ctx, &mut app);
    assert_eq!(entries(&app)[0].2.connection, Connection::Disconnected);
    assert_eq!(entries(&app)[1].2.connection, Connection::Disconnected);
    assert!(app.variax().test_follow_is_enabled());
    source.usb(true, false);
    tick(&ctx, &mut app);
    let new_relay = app.detection.as_ref().unwrap().attachment_key("8-2.1");
    assert_ne!(new_relay, old_relay);
    source.guitar(new_relay);
    tick(&ctx, &mut app);
    assert!(entries(&app)[1].2.verified_attachment().is_some());
    assert!(app.variax().test_follow_is_enabled());
    assert_eq!(
        app.variax().document.as_ref().unwrap().selection(),
        Some(original),
        "verification is not a selector notice"
    );
    assert_eq!(pod.borrow().starts, 1);
    assert!(!app.variax().is_reading());
    app.tabs.active = None;
    let reused = frame(&ctx, &mut app, vec![]);
    assert!(!has_label(&reused.shapes, "Session library reused"));
    app.tabs.active = Some(guitar_tab);
    app.connections.dismiss();
    let destination = Preset::new(4, 2).unwrap();
    assert_ne!(Some((4, 2)), Some(original));
    assert!(
        app.variax_mut()
            .test_deliver_follow_midi(vec![0xc0, destination.program_number()])
    );
    frame(&ctx, &mut app, vec![]);
    let document = app.variax().document.as_ref().unwrap();
    assert_eq!(
        document.selection(),
        Some((4, 2)),
        "the delivered physical selector notice selects its slot"
    );
    assert_eq!(
        document.modified_copy(original).unwrap().name(),
        "Local edit"
    );
    assert!(!app.variax().is_reading());
    app.tabs.active = None;
    let after = frame(&ctx, &mut app, vec![]);
    assert!(!has_label(&after.shapes, "Session library reused"));
}

#[cfg(all(feature = "usb", target_os = "linux"))]
#[test]
fn cold_processes_each_fetch_a_checked_library_with_the_same_saved_data() {
    const CHILD: &str = "VARIAX_TEST_COLD_START_DATA";
    let Some(data) = std::env::var_os(CHILD).map(PathBuf::from) else {
        let data = tempfile::tempdir().unwrap();
        let saved = variax_workbench::bundle::BundleFile::new_default_bundle().unwrap();
        std::fs::write(data.path().join("saved.vwb"), saved.as_bytes()).unwrap();
        let old = data.path().join("variax-library-snapshots/backups");
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("download-30-0-old.vwb"), saved.as_bytes()).unwrap();
        let test = std::thread::current();
        for _ in 0..2 {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", test.name().unwrap(), "--nocapture"])
                .env(CHILD, data.path())
                .env("XDG_RUNTIME_DIR", data.path())
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&output.stdout);
            assert!(
                output.status.success() && stdout.contains("1 passed"),
                "{stdout}\n{}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
        let mut sessions = std::collections::BTreeSet::new();
        for file in std::fs::read_dir(data.path().join("logs")).unwrap() {
            let path = file.unwrap().path();
            if path.extension().and_then(|suffix| suffix.to_str()) != Some("jsonl") {
                continue;
            }
            let text = fs::read_to_string(path).unwrap();
            let records = connection_records(&text);
            let fresh: Vec<_> = records
                .iter()
                .filter(|record| {
                    record["endpoint"] == "variax" && record["outcome"] == "fresh_library"
                })
                .collect();
            assert_eq!(fresh.len(), 1, "{text}");
            assert!(sessions.insert(fresh[0]["session_id"].as_str().unwrap().to_owned()));
            assert!(!text.contains("session_library_reused"));
            assert!(!text.contains("saved.vwb"));
        }
        assert_eq!(sessions.len(), 2);
        assert_eq!(std::fs::read_dir(&old).unwrap().count(), 1);
        assert_eq!(
            std::fs::read(data.path().join("saved.vwb")).unwrap(),
            saved.as_bytes()
        );
        return;
    };

    use variax_workbench::session_log::{SessionLog, Severity};

    let (ctx, mut app, source) = fixture();
    let (log, guard) = SessionLog::open(Some(data.join("logs")), Severity::Trace);
    app.session_log_panel.use_log(log);
    app.defaults.preferences = Some(data.join("editor-preferences.txt"));
    ctx.data_mut(|data| data.insert_temp(egui::Id::new("test-shell-variax-checked-startup"), true));
    app.startup_connection = true;
    source.usb(true, false);
    tick(&ctx, &mut app);
    let relay = app.detection.as_ref().unwrap().attachment_key("8-2.1");
    let state = Rc::new(RefCell::new(FakeSync::default()));
    app.tabs.entries[0].editor = Box::new(SyncEditor {
        state: state.clone(),
        total: 128.try_into().unwrap(),
        consent: false,
    });
    source.guitar(relay);
    app.next_detection = Instant::now();
    app.poll_detection(&ctx);
    let guitar = entries(&app)[1].1;
    app.tabs.active = Some(guitar);
    app.variax_mut().load(&data.join("saved.vwb"));
    assert!(app.variax().document.is_some());
    assert!(!app.tabs.entries[app.tabs.index(guitar).unwrap()].has_session_library());
    frame(&ctx, &mut app, vec![]);
    state.borrow_mut().update = Some(tabs::SyncUpdate::Finished(Ok(())));
    finish_frame_guitar_download(&ctx, &mut app);
    let complete = frame(&ctx, &mut app, vec![]);
    assert!(has_label(&complete.shapes, "Model Sync Complete"));
    assert!(!has_label(
        &complete.shapes,
        "Earlier session library · source guitar unverified"
    ));
    assert_eq!(
        app.tabs.entries[app.tabs.index(guitar).unwrap()]
            .editor
            .source_path(),
        Some(data.join("saved.vwb").as_path()),
    );
    drop(guard);
}

fn click_tab_close(ctx: &egui::Context, app: &mut Workbench, tab: TabId) {
    frame(ctx, app, vec![]);
    let pos = ctx.data(|data| {
        data.get_temp::<Rect>(egui::Id::new(("test-close-tab", tab)))
            .expect("visible tab close button")
            .center()
    });
    let press = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    frame(ctx, app, vec![egui::Event::PointerMoved(pos), press(true)]);
    frame(ctx, app, vec![press(false)]);
}

fn completed_startup_rig() -> StartupRig {
    let mut rig = startup_rig_with_fake_downloads();
    rig.pod.borrow_mut().update = Some(tabs::SyncUpdate::Finished(Ok(())));
    frame(&rig.ctx, &mut rig.app, vec![]);
    frame(&rig.ctx, &mut rig.app, vec![]);
    assert_eq!(rig.guitar.borrow().starts, 1);
    rig.guitar.borrow_mut().update = Some(tabs::SyncUpdate::Finished(Ok(())));
    frame(&rig.ctx, &mut rig.app, vec![]);
    click_sync_label(&rig.ctx, &mut rig.app, "PODxt Live Connected");
    rig.app.connections.dismiss();
    rig
}

#[test]
fn cold_pod_identity_waits_for_next_enumeration_and_reuses_library() {
    let StartupRig {
        ctx,
        mut app,
        source,
        ..
    } = completed_startup_rig();
    let pod_tab = entries(&app)[0].1;
    assert!(app.tabs.entries[app.tabs.index(pod_tab).unwrap()].has_session_library());
    source.usb(false, false);
    tick(&ctx, &mut app);
    source.usb(true, false);
    tick(&ctx, &mut app);
    let early_key = app.detection.as_ref().unwrap().attachment_key("8-2.1");
    let mut bytes = variax_workbench::identity_stage::bridge_reply();
    bytes[12..16].copy_from_slice(&[0, 0, 0, 3]);
    let identity = line6_devices::identity::Identity::parse(&bytes).unwrap();
    source.0.borrow_mut().results.insert(
        early_key.clone(),
        SimulatedOutcome::UnverifiedPod(FirmwareNotice::podxt(&identity).unwrap()),
    );
    tick(&ctx, &mut app);
    let checks = source.0.borrow().completed.len();
    for _ in 0..3 {
        tick(&ctx, &mut app);
    }
    assert_eq!(
        source.0.borrow().completed.len(),
        checks,
        "no identity retry before another enumeration"
    );
    assert_eq!(
        app.tabs.entries[app.tabs.index(pod_tab).unwrap()]
            .device
            .as_ref()
            .unwrap()
            .connection,
        Connection::Disconnected
    );
    source.usb(false, false);
    tick(&ctx, &mut app);
    source.usb(true, false);
    tick(&ctx, &mut app);
    let ready_key = app.detection.as_ref().unwrap().attachment_key("8-2.1");
    assert_ne!(early_key, ready_key);
    source.finish(ready_key, SimulatedGuitar::Silent);
    tick(&ctx, &mut app);
    let pod = app.tabs.entries[app.tabs.index(pod_tab).unwrap()]
        .device
        .as_ref()
        .unwrap();
    assert_eq!(pod.connection, Connection::Present);
    assert_eq!(pod.device.support, DeviceSupport::Verified("3.01"));
    assert!(pod.reuses_session_library());
}

#[test]
fn home_opens_exact_live_editors_and_keeps_offline_editors_separate() {
    use super::super::shell_tests::session_log::shell_records;
    use variax_workbench::session_log::{SessionLog, Severity};
    let StartupRig {
        ctx,
        mut app,
        pod,
        guitar,
        ..
    } = completed_startup_rig();
    let logs = tempfile::tempdir().unwrap();
    let (log, guard) =
        SessionLog::open_lossless_for_test(Some(logs.path().into()), Severity::Trace);
    app.session_log_panel.use_log(log.clone());
    let live_pod = entries(&app)[0].1;
    let live_guitar = entries(&app)[1].1;
    let pod_key = entries(&app)[0].2.device.key.clone();
    let guitar_key = entries(&app)[1].2.device.key.clone();
    click_sync_label(&ctx, &mut app, "Home");
    let home = frame(&ctx, &mut app, vec![]);
    assert!(has_label(&home.shapes, "Connected devices"));
    assert!(has_label(&home.shapes, "Supported devices"));
    assert!(has_label(&home.shapes, "Open live editor"));
    assert!(has_label(&home.shapes, "Open offline editor"));
    assert!(!has_label(&home.shapes, "Open connected editors"));
    assert!(!has_label(&home.shapes, "Open guitar editor"));
    click_home_button(&ctx, &mut app, &pod_key, true);
    let offline_pod = app.tabs.active.unwrap();
    assert!(
        app.tabs.entries[app.tabs.index(offline_pod).unwrap()]
            .device
            .is_none()
    );
    assert_ne!(offline_pod, live_pod);
    click_sync_label(&ctx, &mut app, "Home");
    click_home_button(&ctx, &mut app, &guitar_key, true);
    let offline_guitar = app.tabs.active.unwrap();
    assert!(
        app.tabs.entries[app.tabs.index(offline_guitar).unwrap()]
            .device
            .is_none()
    );
    for (key, expected) in [(&pod_key, live_pod), (&guitar_key, live_guitar)] {
        click_sync_label(&ctx, &mut app, "Home");
        click_home_button(&ctx, &mut app, key, false);
        assert_eq!(app.tabs.active, Some(expected));
        assert_eq!(app.tabs.entries.len(), 4);
    }
    click_sync_label(&ctx, &mut app, "Home");
    click_home_button(&ctx, &mut app, &pod_key, true);
    assert_eq!(app.tabs.active, Some(offline_pod));
    assert_eq!(app.tabs.entries.len(), 4);
    assert_eq!(pod.borrow().starts, 1);
    assert_eq!(guitar.borrow().starts, 1);
    drop(app);
    drop(guard);
    let text = fs::read_to_string(log.status().path.unwrap()).unwrap();
    let records = shell_records(&text);
    for action in ["open_connected_editor", "open_offline_editor"] {
        assert!(
            records.iter().any(
                |record| record["action"]["id"] == action && record["disposition"] == "applied"
            ),
            "{text}"
        );
    }
}

#[test]
fn supported_card_opens_and_refocuses_one_offline_editor() {
    let (ctx, mut app, source) = fixture();
    source.usb(false, false);
    tick(&ctx, &mut app);
    app.connections.dismiss();
    let click = |app: &mut Workbench| {
        frame(&ctx, app, vec![]);
        frame(&ctx, app, vec![]);
        let id = ctx
            .data(|data| {
                data.get_temp::<egui::Id>(egui::Id::new(("home-supported-offline", "workbench-hd")))
            })
            .unwrap();
        let pos = ctx.read_response(id).unwrap().rect.center();
        let pointer = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(
            &ctx,
            app,
            vec![egui::Event::PointerMoved(pos), pointer(true)],
        );
        frame(&ctx, app, vec![pointer(false)]);
    };
    click(&mut app);
    let selected = app.tabs.active.unwrap();
    assert_eq!(
        app.tabs.entries[app.tabs.index(selected).unwrap()]
            .family
            .info()
            .id,
        "workbench-hd"
    );
    assert_eq!(app.tabs.entries.len(), 1);
    click_sync_label(&ctx, &mut app, "Home");
    click(&mut app);
    assert_eq!(app.tabs.active, Some(selected));
    assert_eq!(app.tabs.entries.len(), 1);
}

#[test]
fn home_reopens_clean_complete_editors_without_a_read_and_preserves_dirty_close() {
    let StartupRig {
        ctx,
        mut app,
        source,
        pod,
        guitar,
    } = completed_startup_rig();
    let attached: Vec<_> = entries(&app)
        .into_iter()
        .map(|(_, id, tab)| (id, tab.device.key.clone()))
        .collect();
    let (pod_tab, _) = &attached[0];
    let (guitar_tab, _) = &attached[1];

    click_tab_close(&ctx, &mut app, *pod_tab);
    assert_eq!(app.tabs.active, Some(*guitar_tab));
    click_tab_close(&ctx, &mut app, *guitar_tab);
    assert!(app.tabs.entries.is_empty());
    tick(&ctx, &mut app);
    assert!(
        app.tabs.entries.is_empty(),
        "detection must respect dismissal"
    );

    click_home_button(&ctx, &mut app, &attached[0].1, false);
    click_sync_label(&ctx, &mut app, "Home");
    click_home_button(&ctx, &mut app, &attached[1].1, false);
    click_sync_label(&ctx, &mut app, "Home");
    click_home_button(&ctx, &mut app, &attached[0].1, false);
    frame(&ctx, &mut app, vec![]);
    assert_eq!(app.tabs.active, Some(*pod_tab));
    for (id, key) in &attached {
        let device = &app.tabs.entries[app.tabs.index(*id).unwrap()].device;
        assert_eq!(device.as_ref().unwrap().device.key, *key);
        assert!(device.as_ref().unwrap().verified_attachment().is_some());
    }
    assert_eq!(pod.borrow().starts, 1);
    assert_eq!(guitar.borrow().starts, 1);
    assert_eq!(source.0.borrow().completed.len(), 2);
    let reopened = frame(&ctx, &mut app, vec![]);
    assert!(!has_label(&reopened.shapes, "Reconnected after disconnect"));
    assert!(!has_label(&reopened.shapes, "Download"));

    click_sync_label(&ctx, &mut app, "Increase test gain");
    click_tab_close(&ctx, &mut app, *pod_tab);
    assert_eq!(app.closing_tab, Some(*pod_tab));
    click_sync_label(&ctx, &mut app, "Keep test edits");
    assert!(app.closing_tab.is_none());
    assert_eq!(app.tabs.active, Some(*pod_tab));
    assert_eq!(pod.borrow().gain, 1);
}

#[cfg(feature = "usb")]
#[test]
fn guitar_replug_offers_the_closed_editor_on_the_same_attachment() {
    let StartupRig {
        ctx,
        mut app,
        source,
        pod,
        guitar,
    } = completed_startup_rig();
    let (_, guitar_tab, device) = entries(&app)[1];
    let key = device.device.key.clone();
    let pod_tab = app.tabs.active;
    click_tab_close(&ctx, &mut app, guitar_tab);
    assert_eq!(entries(&app).len(), 1);
    assert_eq!(app.tabs.active, pod_tab);

    simulate_guitar_poll(
        &ctx,
        &mut app,
        &source,
        &key.attachment,
        SimulatedGuitar::Silent,
    );
    let unverified = frame(&ctx, &mut app, vec![]);
    assert!(!has_label(&unverified.shapes, "Open guitar editor"));

    simulate_guitar_poll(
        &ctx,
        &mut app,
        &source,
        &key.attachment,
        SimulatedGuitar::Verified("3.10"),
    );
    let replugged = frame(&ctx, &mut app, vec![]);
    assert!(has_label(&replugged.shapes, "Guitar: Variax 600 3.10"));
    assert!(!has_label(&replugged.shapes, "Open guitar editor"));
    assert_eq!(app.tabs.active, pod_tab);
    assert_eq!(entries(&app).len(), 1);

    click_sync_label(&ctx, &mut app, "Home");
    let opened = click_home_button(&ctx, &mut app, &key, false);
    assert!(!has_label(&opened.shapes, "Device connections"));
    assert_eq!(entries(&app).len(), 2);
    assert_eq!(entries(&app)[1].2.device.key, key);
    assert_eq!(app.tabs.active, Some(guitar_tab));
    assert_eq!(guitar.borrow().starts, 1);
    assert_eq!(pod.borrow().starts, 1);
    assert!(!has_label(
        &frame(&ctx, &mut app, vec![]).shapes,
        "Open guitar editor"
    ));
}

#[cfg(all(feature = "usb", target_os = "linux"))]
#[test]
fn closed_guitar_editor_uses_identity_poll_to_withdraw_and_restore_offer() {
    use super::super::detection::SimulatedJobKind::PollLinuxGuitar;
    use line6_devices::device_lock::FollowDeviceLock;

    const CHILD: &str = "VARIAX_TEST_CLOSED_EDITOR_POLL";
    const WAIT: Duration = Duration::from_secs(10);
    if std::env::var_os(CHILD).is_none() {
        let runtime = tempfile::tempdir().unwrap();
        let (_, module) = module_path!().split_once("::").unwrap();
        let exact = format!(
            "{module}::closed_guitar_editor_uses_identity_poll_to_withdraw_and_restore_offer"
        );
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &exact])
            .env(CHILD, runtime.path())
            .env("XDG_RUNTIME_DIR", runtime.path())
            .output()
            .unwrap();
        assert!(
            child.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&child.stdout),
            String::from_utf8_lossy(&child.stderr)
        );
        return;
    }
    let StartupRig {
        ctx,
        mut app,
        source,
        pod,
        guitar,
    } = completed_startup_rig();
    let (_, guitar_tab, device) = entries(&app)[1];
    let parent = device.device.key.attachment.clone();
    let pod_tab = app.tabs.active;
    click_tab_close(&ctx, &mut app, guitar_tab);
    let companion = app
        .detection
        .as_ref()
        .unwrap()
        .variax_companion_for_test(&parent);
    let lease = FollowDeviceLock::acquire_passive().unwrap();
    let deadline = Instant::now() + WAIT;
    std::thread::scope(|scope| {
        let worker =
            scope.spawn(|| companion.serve(&parent, lease.rig(), &|| Instant::now() >= deadline));
        while !companion.owns(&parent) {
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        for (result, offered) in [
            (SimulatedGuitar::Silent, false),
            (SimulatedGuitar::Verified("3.10"), true),
        ] {
            let completed = source.0.borrow().completed.len();
            source.finish(parent.clone(), result);
            app.detection
                .as_mut()
                .unwrap()
                .make_linux_guitar_poll_due(&parent);
            loop {
                tick(&ctx, &mut app);
                let output = frame(&ctx, &mut app, vec![]);
                if source.0.borrow().completed.len() > completed
                    && app.guitar_editor_offers().next().is_some() == offered
                {
                    assert_eq!(
                        has_label(&output.shapes, "Guitar: Variax 600 3.10"),
                        offered
                    );
                    break;
                }
                assert!(
                    Instant::now() < deadline,
                    "identity poll did not update the offer"
                );
                std::thread::yield_now();
            }
            assert_eq!(
                source.0.borrow().completed.last().unwrap().kind,
                PollLinuxGuitar
            );
            assert_eq!(entries(&app).len(), 1);
            assert_eq!(app.tabs.active, pod_tab);
        }
        assert_eq!(pod.borrow().starts, 1);
        assert_eq!(guitar.borrow().starts, 1);
        assert!(companion.fixture_sweeps().is_empty());
        companion.stop();
        worker.join().unwrap().unwrap();
    });
}

#[test]
fn noticed_vdi_return_offers_the_closed_guitar_editor_after_verification() {
    let StartupRig {
        ctx,
        mut app,
        source,
        pod,
        guitar,
    } = completed_startup_rig();
    let (_, guitar_tab, device) = entries(&app)[1];
    let previous = device.device.key.clone();
    let relay = &previous.attachment;
    let pod_tab = app.tabs.active;
    click_tab_close(&ctx, &mut app, guitar_tab);

    source.notice(relay, SimulatedNotice::Disconnected);
    tick(&ctx, &mut app);
    assert_eq!(entries(&app).len(), 1);
    assert!(app.guitar_editor_offers().next().is_none());

    source.notice(relay, SimulatedNotice::Connected);
    tick(&ctx, &mut app);
    assert_eq!(entries(&app).len(), 1);
    assert!(app.guitar_editor_offers().next().is_none());

    source.guitar(relay.clone());
    tick(&ctx, &mut app);
    let returned = frame(&ctx, &mut app, vec![]);
    assert_eq!(entries(&app).len(), 1);
    assert_eq!(app.tabs.active, pod_tab);
    assert!(has_label(&returned.shapes, "Guitar: Variax 600 3.10"));
    let (_, offered) = app.guitar_editor_offers().next().unwrap();
    let offered = offered.clone();
    assert_ne!(offered, previous);
    assert_eq!(&offered.attachment, relay);

    click_sync_label(&ctx, &mut app, "Home");
    click_home_button(&ctx, &mut app, &offered, false);
    frame(&ctx, &mut app, vec![]);
    let opened = frame(&ctx, &mut app, vec![]);
    assert_eq!(entries(&app).len(), 2);
    assert_eq!(app.tabs.active, Some(guitar_tab));
    let (_, reopened_tab, device) = entries(&app)[1];
    assert_eq!(reopened_tab, guitar_tab);
    assert_eq!(device.device.key, offered);
    assert!(device.verified_attachment().is_some());
    assert!(!has_label(
        &opened.shapes,
        "Earlier session library · source guitar unverified"
    ));
    assert!(!has_label(&opened.shapes, "Open guitar editor"));
    assert_eq!(guitar.borrow().starts, 1);
    assert_eq!(pod.borrow().starts, 1);
}

#[cfg(feature = "usb")]
#[test]
fn mac_transient_identity_loss_keeps_the_editor_and_library_until_reverified() {
    let mut rig = startup_rig_with_log_and_registry(None, Some(30));
    rig.pod.borrow_mut().update = Some(tabs::SyncUpdate::Finished(Ok(())));
    frame(&rig.ctx, &mut rig.app, vec![]);
    frame(&rig.ctx, &mut rig.app, vec![]);
    rig.guitar.borrow_mut().update = Some(tabs::SyncUpdate::Finished(Ok(())));
    frame(&rig.ctx, &mut rig.app, vec![]);
    click_sync_label(&rig.ctx, &mut rig.app, "PODxt Live Connected");
    rig.app.connections.dismiss();
    let guitar_tab = entries(&rig.app)[1].1;
    let key = entries(&rig.app)[1].2.device.key.clone();
    rig.guitar.borrow_mut().gain = 7;
    let active = rig.app.tabs.active;
    let devices = rig
        .app
        .detection
        .as_mut()
        .unwrap()
        .simulate_mac_timed_result(
            &key.attachment,
            SimulatedGuitar::Incomplete,
            registry::DEVICE_PROFILES,
        );
    rig.app.reconcile_connection_inventory(&devices);
    rig.app
        .tabs
        .reconcile_devices(devices, registry::FAMILIES, &rig.app.defaults)
        .unwrap();
    let waiting = frame(&rig.ctx, &mut rig.app, vec![]);
    assert!(!has_label(&waiting.shapes, "Disconnected"));
    assert_eq!(entries(&rig.app)[1].1, guitar_tab);
    assert!(entries(&rig.app)[1].2.verified_attachment().is_none());
    assert!(rig.guitar.borrow().complete_library);
    assert_eq!(rig.guitar.borrow().gain, 7);
    let devices = rig
        .app
        .detection
        .as_mut()
        .unwrap()
        .simulate_mac_timed_result(
            &key.attachment,
            SimulatedGuitar::Verified("3.10"),
            registry::DEVICE_PROFILES,
        );
    rig.app.reconcile_connection_inventory(&devices);
    rig.app
        .tabs
        .reconcile_devices(devices, registry::FAMILIES, &rig.app.defaults)
        .unwrap();
    frame(&rig.ctx, &mut rig.app, vec![]);
    assert_eq!(entries(&rig.app)[1].2.device.key, key);
    assert!(entries(&rig.app)[1].2.verified_attachment().is_some());
    assert_eq!(rig.app.tabs.active, active);
    assert_eq!(rig.guitar.borrow().gain, 7);
    assert_eq!(rig.guitar.borrow().starts, 1);
}

#[cfg(feature = "usb")]
#[test]
fn guitar_replug_keeps_the_open_editor_and_its_edits_on_the_same_attachment() {
    let StartupRig {
        ctx,
        mut app,
        source,
        pod,
        guitar,
    } = completed_startup_rig();
    let (_, guitar_tab, device) = entries(&app)[1];
    let key = device.device.key.clone();
    guitar.borrow_mut().gain = 7;
    let pod_tab = app.tabs.active;

    simulate_guitar_poll(
        &ctx,
        &mut app,
        &source,
        &key.attachment,
        SimulatedGuitar::Silent,
    );
    assert!(entries(&app)[1].2.verified_attachment().is_none());
    simulate_guitar_poll(
        &ctx,
        &mut app,
        &source,
        &key.attachment,
        SimulatedGuitar::Verified("3.10"),
    );
    let replugged = frame(&ctx, &mut app, vec![]);
    assert!(has_label(&replugged.shapes, "Guitar: Variax 600 3.10"));
    assert!(!has_label(&replugged.shapes, "Open guitar editor"));
    assert!(!has_label(&replugged.shapes, "Device connections"));
    assert_eq!(app.tabs.active, pod_tab);
    assert_eq!(entries(&app).len(), 2);
    assert_eq!(entries(&app)[1].1, guitar_tab);
    assert_eq!(entries(&app)[1].2.device.key, key);
    assert!(entries(&app)[1].2.verified_attachment().is_some());
    assert_eq!(guitar.borrow().gain, 7);
    assert_eq!(guitar.borrow().starts, 1);
    assert_eq!(pod.borrow().starts, 1);
}

#[cfg(feature = "usb")]
fn simulate_guitar_poll(
    ctx: &egui::Context,
    app: &mut Workbench,
    source: &FakePresence,
    relay: &AttachmentKey,
    result: SimulatedGuitar,
) {
    source.finish(relay.clone(), result);
    app.detection
        .as_mut()
        .unwrap()
        .make_linux_guitar_poll_due(relay);
    tick(ctx, app);
}

#[test]
fn known_usb_return_restores_a_parked_editor_without_resync() {
    let StartupRig {
        ctx,
        mut app,
        source,
        pod,
        guitar,
    } = completed_startup_rig();
    let original = entries(&app)[0].2.device.key.attachment.clone();
    let pod_tab = entries(&app)[0].1;
    let guitar_tab = entries(&app)[1].1;
    click_tab_close(&ctx, &mut app, pod_tab);
    click_tab_close(&ctx, &mut app, guitar_tab);
    assert!(entries(&app).is_empty());

    source.usb(false, false);
    tick(&ctx, &mut app);
    source.usb(true, false);
    tick(&ctx, &mut app);
    assert!(entries(&app).is_empty());
    let returning = app.detection.as_ref().unwrap().attachment_key("8-2.1");
    assert_ne!(returning, original);
    source.guitar(returning);
    tick(&ctx, &mut app);
    assert_eq!(entries(&app).len(), 2);
    assert!(app.tabs.index(pod_tab).is_some());
    assert!(app.tabs.index(guitar_tab).is_some());
    assert_eq!(pod.borrow().starts, 1);
    assert_eq!(guitar.borrow().starts, 1);
}

#[test]
fn replugged_verified_session_library_reuses_the_existing_editor_without_focus_steal() {
    let StartupRig {
        ctx,
        mut app,
        source,
        pod,
        guitar,
        ..
    } = completed_startup_rig();
    app.connection_inventory.expire_auto_open_for_test();
    frame(&ctx, &mut app, vec![]);
    let pod_tab = entries(&app)[0].1;
    let guitar_tab = entries(&app)[1].1;
    app.tabs.active = Some(guitar_tab);
    source.usb(false, false);
    tick(&ctx, &mut app);
    source.usb(true, false);
    tick(&ctx, &mut app);
    let returning = app.detection.as_ref().unwrap().attachment_key("8-2.1");
    source.guitar(returning);
    tick(&ctx, &mut app);
    frame(&ctx, &mut app, vec![]);
    assert!(app.connection_inventory.pending_auto_open_count_for_test() > 0);
    app.connection_inventory.expire_auto_open_for_test();
    frame(&ctx, &mut app, vec![]);
    assert_eq!(
        app.connection_inventory.pending_auto_open_count_for_test(),
        0
    );
    assert_eq!(entries(&app).len(), 2);
    assert_eq!(entries(&app)[0].1, pod_tab);
    assert_eq!(entries(&app)[1].1, guitar_tab);
    assert_eq!(app.tabs.active, Some(guitar_tab));
    assert_eq!(pod.borrow().starts, 1);
    assert_eq!(guitar.borrow().starts, 1);
}

#[cfg(feature = "usb")]
#[test]
fn usb_replug_after_follow_loss_keeps_the_library_and_tabs_on_all_vdi_routes() {
    for registry_id in [Some(30), None, Some((1 << 63) | 30)] {
        let mac = registry_id == Some(30);
        let StartupRig {
            ctx,
            mut app,
            source,
            pod,
            guitar,
        } = startup_rig_with_log_and_registry(None, registry_id);
        pod.borrow_mut().update = Some(tabs::SyncUpdate::Finished(Ok(())));
        frame(&ctx, &mut app, vec![]);
        frame(&ctx, &mut app, vec![]);
        guitar.borrow_mut().update = Some(tabs::SyncUpdate::Finished(Ok(())));
        frame(&ctx, &mut app, vec![]);
        click_sync_label(&ctx, &mut app, "PODxt Live Connected");
        app.connections.dismiss();
        let active = app.tabs.active;
        let (_, guitar_tab, old_guitar) = entries(&app)[1];
        let old_guitar = old_guitar.device.key.clone();

        // The owner log delivered the Follow loss before the USB inventory scan.
        app.apply_device_event(
            guitar_tab,
            tabs::DeviceEvent::GuitarDisconnected(old_guitar.clone()),
        );
        let verify_no_routine_details = |output: egui::FullOutput| {
            for label in [
                "Earlier session library · source guitar unverified",
                "Session library reused",
                "Reconnected after disconnect",
            ] {
                assert!(!has_label(&output.shapes, label), "{label}");
            }
        };
        verify_no_routine_details(frame(&ctx, &mut app, vec![]));
        source.usb(false, false);
        tick(&ctx, &mut app);
        frame(&ctx, &mut app, vec![]);
        let lost = frame(&ctx, &mut app, vec![]);
        assert!(has_label(
            &lost.shapes,
            connections::ReconnectStatus::Disconnected.label()
        ));
        verify_no_routine_details(lost);

        source.0.borrow_mut().registry_id = registry_id.map(|id| id + 1);
        source.usb(true, false);
        tick(&ctx, &mut app);
        let relay = app.detection.as_ref().unwrap().attachment_key("8-2.1");
        assert_ne!(relay, old_guitar.attachment);
        assert_eq!(relay.usb_attachment_token(), registry_id.map(|id| id + 1));
        if registry_id.is_some() && !mac {
            assert_eq!(
                relay.routes.variax,
                line6_devices::session::RouteClass::WindowsVariaxViaPodxtUsb
            );
            assert!(relay.usb_registry_id().is_none());
        }
        source.finish(relay.clone(), SimulatedGuitar::Silent);
        if mac {
            app.detection.as_mut().unwrap().make_mac_identity_due();
        }
        tick(&ctx, &mut app);
        assert!(entries(&app)[0].2.reuses_session_library());
        verify_no_routine_details(frame(&ctx, &mut app, vec![]));

        source.guitar(relay.clone());
        if mac {
            app.detection.as_mut().unwrap().make_mac_identity_due();
        } else {
            app.detection
                .as_mut()
                .unwrap()
                .make_linux_guitar_poll_due(&relay);
        }
        tick(&ctx, &mut app);
        let (_, returned_tab, device) = entries(&app)[1];
        assert_eq!(returned_tab, guitar_tab);
        assert!(device.reuses_session_library());
        assert_eq!(device.device.key.attachment, relay);
        verify_no_routine_details(frame(&ctx, &mut app, vec![]));

        if mac {
            // Reconciliation also stays consistent when the returned route is verified again.
            let devices = app.detection.as_mut().unwrap().simulate_mac_timed_result(
                &relay,
                SimulatedGuitar::Verified("3.10"),
                registry::DEVICE_PROFILES,
            );
            app.reconcile_connection_inventory(&devices);
            app.tabs
                .reconcile_devices(devices, registry::FAMILIES, &app.defaults)
                .unwrap();
            verify_no_routine_details(frame(&ctx, &mut app, vec![]));
        }
        assert_reconnect_window_completes(&ctx, &mut app, &old_guitar);
        assert_eq!(app.tabs.active, active);
        assert_eq!(pod.borrow().starts, 1);
        assert_eq!(guitar.borrow().starts, 1);
    }
}

#[cfg(feature = "usb")]
fn assert_reconnect_window_completes(
    ctx: &egui::Context,
    app: &mut Workbench,
    key: &super::super::detection::DeviceKey,
) {
    use connections::ReconnectStatus;
    let started = Instant::now();
    let show_at = |app: &mut Workbench, now| {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1200.0, 820.0))),
                ..Default::default()
            },
            |ctx| {
                connections::show(ctx, &mut app.connections, now, |_, _, _| false);
            },
        )
    };
    let reconnecting = show_at(app, started);
    assert!(has_label(&reconnecting.shapes, "Device connections"));
    assert!(matches!(
        app.editor_reconnect_status(key),
        Some(ReconnectStatus::Reconnecting | ReconnectStatus::Connected)
    ));
    let connected = show_at(app, started + Duration::from_secs(1));
    assert!(has_label(
        &connected.shapes,
        ReconnectStatus::Connected.label()
    ));
    assert_eq!(
        app.editor_reconnect_status(key),
        Some(ReconnectStatus::Connected)
    );
    let closed = show_at(app, started + Duration::from_secs(3));
    assert!(!has_label(&closed.shapes, "Device connections"));
    assert!(app.editor_reconnect_status(key).is_none());
}

#[cfg(feature = "usb")]
#[test]
fn guitar_cable_replug_has_the_same_presentation_on_mac_and_linux() {
    for registry_id in [Some(30), None] {
        let StartupRig {
            ctx,
            mut app,
            source,
            pod,
            guitar,
        } = startup_rig_with_log_and_registry(None, registry_id);
        pod.borrow_mut().update = Some(tabs::SyncUpdate::Finished(Ok(())));
        frame(&ctx, &mut app, vec![]);
        frame(&ctx, &mut app, vec![]);
        guitar.borrow_mut().update = Some(tabs::SyncUpdate::Finished(Ok(())));
        frame(&ctx, &mut app, vec![]);
        click_sync_label(&ctx, &mut app, "PODxt Live Connected");
        app.connections.dismiss();
        let active = app.tabs.active;
        let (_, guitar_tab, old) = entries(&app)[1];
        let old = old.device.key.clone();

        app.apply_device_event(
            guitar_tab,
            tabs::DeviceEvent::GuitarDisconnected(old.clone()),
        );
        frame(&ctx, &mut app, vec![]);
        let lost = frame(&ctx, &mut app, vec![]);
        assert!(has_label(
            &lost.shapes,
            connections::ReconnectStatus::Disconnected.label()
        ));
        assert_eq!(
            app.editor_reconnect_status(&old),
            Some(connections::ReconnectStatus::Disconnected)
        );

        source.notice(&old.attachment, SimulatedNotice::Connected);
        source.guitar(old.attachment.clone());
        guitar.borrow_mut().reconnect_complete = true;
        if registry_id.is_some() {
            app.detection.as_mut().unwrap().make_mac_identity_due();
        }
        tick(&ctx, &mut app);
        let (_, returned, device) = entries(&app)[1];
        assert_eq!(returned, guitar_tab);
        assert!(device.verified_attachment().is_some());
        assert_ne!(device.device.key, old);
        assert_reconnect_window_completes(&ctx, &mut app, &old);
        assert_eq!(app.tabs.active, active);
        assert_eq!(pod.borrow().starts, 1);
        assert_eq!(guitar.borrow().starts, 1);
    }
}

#[cfg(feature = "usb")]
#[test]
fn a_different_usb_port_preserves_a_verified_same_model_session() {
    let StartupRig {
        ctx,
        mut app,
        source,
        pod,
        guitar,
    } = completed_startup_rig();
    let old_pod = entries(&app)[0].1;
    let old_guitar = entries(&app)[1].1;
    source.usb_paths(&["8-4"], false);
    tick(&ctx, &mut app);
    assert_eq!(entries(&app)[0].2.connection, Connection::Disconnected);
    assert_eq!(entries(&app)[1].2.connection, Connection::Disconnected);
    let route = app.detection.as_ref().unwrap().attachment_key("8-4");
    source.guitar(route.clone());
    tick(&ctx, &mut app);
    if entries(&app)[1].2.verified_attachment().is_none() {
        source.guitar(route.clone());
        app.detection
            .as_mut()
            .unwrap()
            .make_linux_guitar_poll_due(&route);
        tick(&ctx, &mut app);
    }
    let entries = entries(&app);
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].1, old_pod);
    assert_eq!(entries[1].1, old_guitar);
    assert!(
        entries
            .iter()
            .all(|(_, _, device)| device.reuses_session_library())
    );
    assert_eq!(pod.borrow().starts, 1);
    assert_eq!(guitar.borrow().starts, 1);
}

#[test]
fn a_different_verified_model_uses_a_new_tab_and_reports_the_mismatch() {
    let StartupRig { ctx, mut app, .. } = completed_startup_rig();
    let old = entries(&app)[0].1;
    let mut replacement = entries(&app)[0].2.device.clone();
    replacement.model = "Different PODxt model";
    replacement.key.attachment.generation += 1;
    let detected = vec![replacement];
    app.reconcile_connection_inventory(&detected);
    app.tabs
        .reconcile_devices(detected, registry::FAMILIES, &app.defaults)
        .unwrap();

    let tabs = entries(&app);
    assert_eq!(tabs[0].1, old);
    assert_eq!(tabs[0].2.connection, Connection::Disconnected);
    assert_eq!(tabs[2].2.device.model, "Different PODxt model");
    assert!(!tabs[2].2.reuses_session_library());
    frame(&ctx, &mut app, vec![]);
    let output = frame(&ctx, &mut app, vec![]);
    assert!(has_label(
        &output.shapes,
        "Expected PODxt Live, but found Different PODxt model. Open the new device’s editor to use it."
    ));
}

#[test]
fn home_only_offers_live_editors_for_verified_devices() {
    let (ctx, mut app, source) = fixture();
    source.usb(false, true);
    tick(&ctx, &mut app);
    assert!(!has_label(
        &frame(&ctx, &mut app, vec![]).shapes,
        "Open live editor"
    ));
    source.usb(true, true);
    tick(&ctx, &mut app);
    click_sync_label(&ctx, &mut app, "Home");
    assert!(!has_label(
        &frame(&ctx, &mut app, vec![]).shapes,
        "Open live editor"
    ));

    let attachment = entries(&app)[0].2.device.key.attachment.clone();
    source.finish(attachment, SimulatedGuitar::Silent);
    tick(&ctx, &mut app);
    app.connections.dismiss();
    let healthy_pod = frame(&ctx, &mut app, vec![]);
    assert!(has_label(&healthy_pod.shapes, "Open live editor"));
    assert!(!has_label(&healthy_pod.shapes, "Retry guitar connection"));
    let y = |label| visible_label_position(&healthy_pod, label).unwrap().y;
    assert!(y("Connected devices") < y("Open live editor"));
    assert!(y("Open live editor") < y("Supported devices"));
    assert!(y("Supported devices") < y("Variax 300/600"));

    source.0.borrow_mut().fail = true;
    tick(&ctx, &mut app);
    let uncertain = frame(&ctx, &mut app, vec![]);
    assert!(!has_label(&uncertain.shapes, "Open live editor"));
    assert!(!has_label(&uncertain.shapes, "Retry guitar connection"));
    assert!(has_label(&uncertain.shapes, "Open offline editor"));
}

#[test]
fn readiness_and_metadata_uncertainty_preserve_both_completed_attachments() {
    let StartupRig {
        ctx,
        mut app,
        source,
        pod,
        guitar,
    } = completed_startup_rig();
    let pod_attachment = app
        .connection_inventory
        .attachment_for_test("8-2.1", "podxt");
    let guitar_attachment = app
        .connection_inventory
        .attachment_for_test("8-2.1", "variax");
    let initial: Vec<_> = entries(&app)
        .into_iter()
        .map(|(_, id, tab)| (id, tab.device.key.clone()))
        .collect();
    click_sync_label(&ctx, &mut app, "Home");

    for set_uncertain in [
        (|snapshot: &mut FakeSnapshot, on| snapshot.fail = on) as fn(&mut FakeSnapshot, bool),
        |snapshot: &mut FakeSnapshot, on| snapshot.interfaces_unavailable = on,
    ] {
        set_uncertain(&mut source.0.borrow_mut(), true);
        tick(&ctx, &mut app);
        assert!(
            entries(&app)
                .iter()
                .all(|entry| entry.2.verified_attachment().is_none())
        );
        assert!(!has_label(
            &frame(&ctx, &mut app, vec![]).shapes,
            "Open live editor"
        ));

        set_uncertain(&mut source.0.borrow_mut(), false);
        tick(&ctx, &mut app);
        let restored = frame(&ctx, &mut app, vec![]);
        assert!(has_label(&restored.shapes, "Open live editor"));
        assert!(!has_label(&restored.shapes, "Reconnected after disconnect"));
        assert!(app.connections.is_complete(pod_attachment));
        assert!(app.connections.is_complete(guitar_attachment));
        for ((_, id, current), (old_id, old_key)) in entries(&app).into_iter().zip(&initial) {
            assert_eq!(id, *old_id);
            assert_eq!(current.device.key, *old_key);
        }
    }
    assert_eq!(pod.borrow().starts, 1);
    assert_eq!(guitar.borrow().starts, 1);
    assert_eq!(source.0.borrow().completed.len(), 2);
}

#[test]
fn replacement_requires_live_verification_but_preserves_dirty_editors_and_local_banks() {
    let StartupRig {
        ctx,
        mut app,
        source,
        pod,
        guitar,
    } = completed_startup_rig();
    let pod_tab = entries(&app)[0].1;
    let guitar_tab = entries(&app)[1].1;
    let old_parent = entries(&app)[0].2.device.key.attachment.clone();
    let old_guitar = entries(&app)[1].2.device.key.clone();
    let old_pod_row = app
        .connection_inventory
        .attachment_for_test("8-2.1", "podxt");
    let old_guitar_row = app
        .connection_inventory
        .attachment_for_test("8-2.1", "variax");
    click_sync_label(&ctx, &mut app, "Increase test gain");
    click_sync_label(&ctx, &mut app, "Home");
    click_home_button(&ctx, &mut app, &old_guitar, false);
    click_sync_label(&ctx, &mut app, "Increase test gain");
    let selected = app.tabs.active;

    // Identical coordinates can be occupied by a new relay and guitar.
    source.usb(false, false);
    tick(&ctx, &mut app);
    source.usb(true, false);
    tick(&ctx, &mut app);
    let new_parent = app.detection.as_ref().unwrap().attachment_key("8-2.1");
    assert_ne!(old_parent, new_parent);
    assert!(
        entries(&app)
            .iter()
            .all(|entry| entry.2.verified_attachment().is_none())
    );

    source.finish(new_parent.clone(), unverified_guitar(b"0309"));
    tick(&ctx, &mut app);
    assert!(entries(&app)[0].2.verified_attachment().is_some());
    assert!(entries(&app)[1].2.verified_attachment().is_none());
    assert!(!app.connections.is_complete(old_pod_row));
    assert!(!app.connections.is_complete(old_guitar_row));

    source.guitar(new_parent.clone());
    app.refresh_guitar(&ctx, &new_parent);
    let returned = frame(&ctx, &mut app, vec![]);
    assert!(!has_label(&returned.shapes, "Reconnected after disconnect"));
    assert!(!has_label(&returned.shapes, "Download"));
    assert_eq!(app.tabs.active, selected);
    assert_eq!(entries(&app)[0].1, pod_tab);
    assert_eq!(entries(&app)[1].1, guitar_tab);
    assert_ne!(entries(&app)[1].2.device.key, old_guitar);
    for (_, _, tab) in entries(&app) {
        assert!(tab.verified_attachment().is_some());
        assert_eq!(tab.device.key.attachment, new_parent);
    }
    assert!(
        app.connections.is_complete(
            app.connection_inventory
                .attachment_for_test("8-2.1", "podxt")
        )
    );
    assert!(
        app.connections.is_complete(
            app.connection_inventory
                .attachment_for_test("8-2.1", "variax")
        )
    );
    // The unsupported reply holds the old library offline until the
    // same model verifies again on the new attachment.
    assert_eq!(pod.borrow().starts, 1);
    assert_eq!(guitar.borrow().starts, 1);
    assert_eq!(pod.borrow().gain, 1);
    assert_eq!(guitar.borrow().gain, 1);
}

#[test]
fn narrow_home_connected_actions_accept_tab_shift_tab_enter_and_space() {
    let StartupRig { ctx, mut app, .. } = completed_startup_rig();
    let live_pod = entries(&app)[0].1;
    let live_guitar = entries(&app)[1].1;
    let pod_key = entries(&app)[0].2.device.key.clone();
    let guitar_key = entries(&app)[1].2.device.key.clone();
    click_sync_label(&ctx, &mut app, "Home");

    let draw = |app: &mut Workbench, events, modifiers| {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(375.0, 820.0))),
                modifiers,
                events,
                ..Default::default()
            },
            |ctx| app.render(ctx),
        )
    };
    let press = |app: &mut Workbench, key, modifiers| {
        for pressed in [true, false] {
            draw(
                app,
                vec![egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers,
                }],
                modifiers,
            );
        }
    };
    // Let egui advance its interaction rectangles after the toolbar wraps on resize.
    draw(&mut app, vec![], egui::Modifiers::NONE);
    let _ = draw(&mut app, vec![], egui::Modifiers::NONE);
    let open_pod = home_button_id(&ctx, &app, &pod_key, false);
    let open_guitar = home_button_id(&ctx, &app, &guitar_key, false);
    let focused = |id| ctx.memory(|memory| memory.focused() == Some(id));
    let find_focus = |app: &mut Workbench, id, modifiers| {
        for _ in 0..36 {
            if focused(id) {
                break;
            }
            press(app, egui::Key::Tab, modifiers);
        }
        assert!(focused(id), "Connected action must be keyboard focusable");
    };

    find_focus(&mut app, open_guitar, egui::Modifiers::NONE);
    find_focus(&mut app, open_pod, egui::Modifiers::SHIFT);
    press(&mut app, egui::Key::Space, egui::Modifiers::NONE);
    assert_eq!(app.tabs.active, Some(live_pod));

    press(&mut app, egui::Key::Tab, egui::Modifiers::NONE);
    for _ in 0..36 {
        let Some(response) = ctx
            .memory(|memory| memory.focused())
            .and_then(|id| ctx.read_response(id))
        else {
            press(&mut app, egui::Key::Tab, egui::Modifiers::NONE);
            continue;
        };
        if response.rect == app.tab_buttons["home"] {
            break;
        }
        press(&mut app, egui::Key::Tab, egui::Modifiers::NONE);
    }
    let home = ctx.memory(|memory| memory.focused()).unwrap();
    assert_eq!(
        ctx.read_response(home).unwrap().rect,
        app.tab_buttons["home"]
    );
    press(&mut app, egui::Key::Enter, egui::Modifiers::NONE);
    assert!(app.tabs.active.is_none());
    find_focus(&mut app, open_guitar, egui::Modifiers::NONE);
    press(&mut app, egui::Key::Enter, egui::Modifiers::NONE);
    assert_eq!(app.tabs.active, Some(live_guitar));
}

#[test]
fn closed_incomplete_editor_recovers_through_a_new_checked_read_on_home() {
    let (ctx, mut app, source) = fixture();
    source.usb(true, false);
    tick(&ctx, &mut app);
    let original = entries(&app)[0].1;
    let key = entries(&app)[0].2.device.key.clone();
    let parent = entries(&app)[0].2.device.key.attachment.clone();
    source.finish(parent, SimulatedGuitar::Silent);
    tick(&ctx, &mut app);
    app.connections.dismiss();
    click_tab_close(&ctx, &mut app, original);
    assert!(app.tabs.entries.is_empty());

    click_home_button(&ctx, &mut app, &key, false);
    let (.., reopened, tab) = entries(&app)[0];
    assert_ne!(reopened, original);
    assert!(tab.verified_attachment().is_some());
    let state = Rc::new(RefCell::new(FakeSync::default()));
    app.tabs.entries[0].editor = Box::new(SyncEditor {
        state: state.clone(),
        total: 128.try_into().unwrap(),
        consent: false,
    });
    frame(&ctx, &mut app, vec![]);
    assert_eq!(state.borrow().starts, 1);
    state.borrow_mut().update = Some(tabs::SyncUpdate::Finished(Ok(())));
    let completed = frame(&ctx, &mut app, vec![]);
    assert!(has_label(&completed.shapes, "Model Sync Complete"));
    assert!(!has_label(
        &completed.shapes,
        "Reconnected after disconnect"
    ));
}

#[test]
fn logging_manual_detect_cancel_does_not_schedule_a_scan_on_the_fake_source() {
    use super::super::shell_tests::session_log::shell_records;
    use variax_workbench::session_log::{SessionLog, Severity};

    let (ctx, mut app, source) = fixture();
    let root = tempfile::tempdir().unwrap();
    let (log, guard) =
        SessionLog::open_lossless_for_test(Some(root.path().join("logs")), Severity::Trace);
    app.session_log_panel.use_log(log.clone());
    tick(&ctx, &mut app);
    app.next_detection = Instant::now() + Duration::from_secs(60);
    let reads = source.0.borrow().reads;

    detection_button(&ctx, &mut app, "detect");
    assert!(app.detect_confirmation.is_some());
    detection_button(&ctx, &mut app, "no");
    assert!(app.detect_confirmation.is_none());
    for _ in 0..3 {
        frame(&ctx, &mut app, vec![]);
    }
    assert_eq!(source.0.borrow().reads, reads);
    assert!(source.0.borrow().completed.is_empty());

    drop(guard);
    let text = fs::read_to_string(log.status().path.unwrap()).unwrap();
    let records = shell_records(&text);
    assert_eq!(records.len(), 2, "{text}");
    for (record, (id, disposition)) in records.iter().zip([
        ("detect_devices", "accepted"),
        ("confirm_detection", "cancelled"),
    ]) {
        assert_eq!(record["action"]["id"], id);
        assert_eq!(record["action"]["input"], "button");
        assert_eq!(record["disposition"], disposition);
        assert_eq!(record["endpoint"], "workbench");
    }
}

#[test]
fn logging_progress_close_records_only_the_enabled_manual_click() {
    use super::super::shell_tests::session_log::shell_records;
    use connections::{Attachment, COMPLETE_PAUSE, Detection, Device, Verification};
    use variax_workbench::session_log::{SessionLog, Severity};

    let (ctx, mut app, source) = fixture();
    let root = tempfile::tempdir().unwrap();
    let (log, guard) =
        SessionLog::open_lossless_for_test(Some(root.path().join("logs")), Severity::Trace);
    app.session_log_panel.use_log(log.clone());
    app.next_detection = Instant::now() + Duration::from_secs(60);

    assert!(app.connections.begin_detection());
    app.connections
        .report_diagnostic("Fixture diagnostic".into());
    frame(&ctx, &mut app, vec![]);
    click_sync_label(&ctx, &mut app, "Close");
    assert!(has_label(
        &frame(&ctx, &mut app, vec![]).shapes,
        "Device connections"
    ));

    app.connections.detection(Detection::Complete);
    click_sync_label(&ctx, &mut app, "Close");
    assert!(!has_label(
        &frame(&ctx, &mut app, vec![]).shapes,
        "Device connections"
    ));

    let attachment = Attachment {
        device: 1,
        generation: 1,
    };
    app.connections.arrived(
        attachment,
        Device {
            name: "Fixture device".into(),
            artwork: None,
            offline_editor: None,
            upstream: None,
        },
    );
    app.connections.verified(attachment, Verification::Verified);
    let read = app
        .connections
        .started(attachment, 1.try_into().unwrap())
        .unwrap();
    app.connections.finished(read, Ok(()));
    let completed = frame(&ctx, &mut app, vec![]);
    assert!(has_label(&completed.shapes, "Model Sync Complete"));
    std::thread::sleep(COMPLETE_PAUSE);

    for _ in 0..3 {
        assert!(!has_label(
            &frame(&ctx, &mut app, vec![]).shapes,
            "Device connections"
        ));
    }
    assert_eq!(source.0.borrow().reads, 0);
    assert!(source.0.borrow().completed.is_empty());

    drop(guard);
    let text = fs::read_to_string(log.status().path.unwrap()).unwrap();
    let records = shell_records(&text);
    assert_eq!(records.len(), 1, "{text}");
    let close = &records[0];
    assert_eq!(close["category"], "ui");
    assert_eq!(close["severity"], "TRACE");
    assert_eq!(close["action"]["id"], "close_sync_progress");
    assert_eq!(close["action"]["input"], "button");
    assert_eq!(close["disposition"], "applied");
    assert_eq!(close["endpoint"], "workbench");
    assert!(!text.contains("\"category\":\"transport\""));
}

#[cfg(all(feature = "usb", any(target_os = "linux", target_os = "macos")))]
fn startup_backup_frame(
    ctx: &egui::Context,
    app: &mut Workbench,
    events: Vec<egui::Event>,
) -> egui::FullOutput {
    ctx.run(
        egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1200.0, 820.0))),
            events,
            ..Default::default()
        },
        |ctx| {
            app.poll_backup(ctx);
            app.startup_backup_dialog(ctx);
            app.poll_picker(ctx);
        },
    )
}

#[cfg(all(feature = "usb", any(target_os = "linux", target_os = "macos")))]
fn click_startup_backup(ctx: &egui::Context, app: &mut Workbench, id: &str) {
    let pos = app.device_check_buttons[id].center();
    let event = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    startup_backup_frame(ctx, app, vec![egui::Event::PointerMoved(pos), event(true)]);
    startup_backup_frame(ctx, app, vec![event(false)]);
}

#[cfg(all(feature = "usb", any(target_os = "linux", target_os = "macos")))]
#[path = "../../../tests/common/workbench_hd_download.rs"]
#[allow(clippy::duplicate_mod)] // Share the HD worker fixture with its existing controller tests.
mod startup_hd_fake;

#[cfg(all(feature = "usb", any(target_os = "linux", target_os = "macos")))]
#[test]
fn startup_hd_skip_remembers_without_starting_a_worker() {
    let folder = tempfile::tempdir().unwrap();
    let (ctx, mut app, source) = fixture();
    source.usb(true, false);
    tick(&ctx, &mut app);
    let relay = app.detection.as_ref().unwrap().attachment_key("8-2.1");
    source.finish(relay, SimulatedGuitar::Silent);
    tick(&ctx, &mut app);
    let mut hd = entries(&app)[0].2.device.clone();
    hd.key.family_id = "workbench-hd";
    hd.key.attachment.path = "synthetic-hd".into();
    hd.model = "Workbench HD";
    app.tabs
        .open_device(hd, registry::FAMILIES, &app.defaults)
        .unwrap();
    app.defaults.preferences = Some(folder.path().join("editor-preferences.txt"));
    app.backup_root = Some(folder.path().join("backup"));
    app.startup_backup_enabled = true;
    startup_backup_frame(&ctx, &mut app, vec![]);
    startup_backup_frame(&ctx, &mut app, vec![]);
    click_startup_backup(&ctx, &mut app, "startup-backup-skip");
    assert!(variax_workbench::startup_backup_decided_in(
        folder.path(),
        None,
        "workbench-hd"
    ));
    assert!(app.backup_rx.is_none());
}

#[cfg(all(feature = "usb", any(target_os = "linux", target_os = "macos")))]
#[test]
fn startup_hd_release_failure_cannot_report_success() {
    let folder = tempfile::tempdir().unwrap();
    let (ctx, mut app, source) = fixture();
    source.usb(true, false);
    tick(&ctx, &mut app);
    let relay = app.detection.as_ref().unwrap().attachment_key("8-2.1");
    source.finish(relay, SimulatedGuitar::Silent);
    tick(&ctx, &mut app);
    let mut hd = entries(&app)[0].2.device.clone();
    hd.key.family_id = "workbench-hd";
    hd.key.attachment.path = "synthetic-hd".into();
    hd.model = "Workbench HD";
    app.tabs
        .open_device(hd, registry::FAMILIES, &app.defaults)
        .unwrap();
    app.defaults.preferences = Some(folder.path().join("editor-preferences.txt"));
    app.backup_root = Some(folder.path().join("backup"));
    app.startup_backup_enabled = true;
    startup_backup_frame(&ctx, &mut app, vec![]);
    startup_backup_frame(&ctx, &mut app, vec![]);
    click_startup_backup(&ctx, &mut app, "podxt");
    app.device_check_backup_fixture = Some(Box::new(|choice, _, _| {
        assert_eq!(choice, BackupChoice::WorkbenchHd);
        let (worker, _, released) = startup_hd_fake::worker_after(None, true);
        let result = loop {
            match worker.try_recv() {
                Ok(line6_devices::family::workbench_hd::worker::Message::Finished(result)) => {
                    break result;
                }
                Ok(_) | Err(std::sync::mpsc::TryRecvError::Empty) => std::thread::yield_now(),
                Err(error) => return Err(error.to_string()),
            }
        };
        worker.join().map_err(|_| "worker panicked")?;
        assert_eq!(released.load(std::sync::atomic::Ordering::SeqCst), 1);
        result?;
        Err("fake release unexpectedly succeeded".into())
    }));
    click_startup_backup(&ctx, &mut app, "startup-backup-yes");
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let output = startup_backup_frame(&ctx, &mut app, vec![]);
        if has_label(&output.shapes, "Workbench HD backup failed.") {
            break;
        }
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    }
    assert!(
        app.backup_results
            .iter()
            .all(|result| result.folder.is_none())
    );
}

#[cfg(all(feature = "usb", any(target_os = "linux", target_os = "macos")))]
#[test]
fn startup_hd_offer_uses_shared_consent_progress_and_checked_release() {
    let folder = tempfile::tempdir().unwrap();
    let (ctx, mut app, source) = fixture();
    source.usb(true, false);
    tick(&ctx, &mut app);
    let parent = entries(&app)[0].2.device.key.attachment.clone();
    source.guitar(parent);
    tick(&ctx, &mut app);
    let mut hd = entries(&app)
        .iter()
        .find(|row| row.0 == "podxt")
        .unwrap()
        .2
        .device
        .clone();
    hd.key.family_id = "workbench-hd";
    hd.key.attachment.path = "synthetic-hd".into();
    hd.model = "Workbench HD";
    app.tabs
        .open_device(hd, registry::FAMILIES, &app.defaults)
        .unwrap();
    app.defaults.preferences = Some(folder.path().join("editor-preferences.txt"));
    app.backup_root = Some(folder.path().join("backup"));
    app.startup_backup_enabled = true;
    startup_backup_frame(&ctx, &mut app, vec![]);
    let output = startup_backup_frame(&ctx, &mut app, vec![]);
    assert!(has_label(&output.shapes, "Variax"));
    assert!(has_label(&output.shapes, "PODxt Live"));
    assert!(has_label(&output.shapes, "Workbench HD"));
    click_startup_backup(&ctx, &mut app, "variax");
    click_startup_backup(&ctx, &mut app, "podxt");
    let (resume, wait) = std::sync::mpsc::channel();
    let target = folder.path().join("backup/synthetic-hd");
    let saved = target.clone();
    app.device_check_backup_fixture = Some(Box::new(move |choice, _, tx| {
        assert_eq!(choice, BackupChoice::WorkbenchHd);
        tx.send(DeviceOperationEvent::Progress(
            "Workbench HD 1 of 60".into(),
        ))
        .unwrap();
        wait.recv().unwrap();
        let (worker, _, released) = startup_hd_fake::worker_after(None, false);
        let slots = loop {
            match worker.try_recv() {
                Ok(line6_devices::family::workbench_hd::worker::Message::Finished(result)) => {
                    break result?;
                }
                Ok(_) | Err(std::sync::mpsc::TryRecvError::Empty) => std::thread::yield_now(),
                Err(error) => return Err(error.to_string()),
            }
        };
        worker.join().map_err(|_| "worker panicked")?;
        assert_eq!(released.load(std::sync::atomic::Ordering::SeqCst), 1);
        Ok(BackupResult::WorkbenchHd {
            folder: saved,
            notice: format!("Stored entries read: {} of 60.", slots.len()),
        })
    }));
    click_startup_backup(&ctx, &mut app, "startup-backup-yes");
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let output = startup_backup_frame(&ctx, &mut app, vec![]);
        if has_label(&output.shapes, "Workbench HD 1 of 60") {
            break;
        }
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    }
    resume.send(()).unwrap();
    while app.backup_rx.is_some() {
        assert!(Instant::now() < deadline);
        startup_backup_frame(&ctx, &mut app, vec![]);
        std::thread::yield_now();
    }
    let output = startup_backup_frame(&ctx, &mut app, vec![]);
    assert!(has_label(&output.shapes, "Workbench HD backup succeeded."));
    assert!(has_label(&output.shapes, "Stored entries read: 60 of 60."));
    assert!(has_label(&output.shapes, &target.display().to_string()));
}

#[cfg(all(feature = "usb", any(target_os = "linux", target_os = "macos")))]
#[test]
fn startup_backup_offers_both_verified_families_and_remembers_one_skip() {
    use variax_workbench::session_log::{SessionLog, Severity};

    let folder = tempfile::tempdir().unwrap();
    let (ctx, mut app, source) = fixture();
    source.usb(true, false);
    tick(&ctx, &mut app);
    let parent = entries(&app)[0].2.device.key.attachment.clone();
    source.guitar(parent);
    tick(&ctx, &mut app);
    let (log, guard) =
        SessionLog::open_lossless_for_test(Some(folder.path().into()), Severity::Trace);
    app.session_log_panel.use_log(log.clone());
    app.defaults.preferences = Some(folder.path().join("editor-preferences.txt"));
    app.backup_root = Some(folder.path().join("Documents/Rig Check/backup"));
    app.startup_backup_enabled = true;
    app.startup_connection = true;
    startup_backup_frame(&ctx, &mut app, vec![]);
    assert!(app.startup_backup.is_empty());
    app.startup_connection = false;
    startup_backup_frame(&ctx, &mut app, vec![]);
    let output = startup_backup_frame(&ctx, &mut app, vec![]);
    assert!(has_label(&output.shapes, "Variax"));
    assert!(has_label(&output.shapes, "PODxt Live"));
    assert_eq!(app.startup_backup.len(), 2);
    assert!(
        ctx.memory(|memory| memory.has_focus(app.device_check_button_ids["startup-backup-yes"]))
    );
    click_startup_backup(&ctx, &mut app, "startup-backup-skip");
    assert_eq!(
        fs::read_to_string(folder.path().join("first-backup-offer-variax-podxt.txt")).unwrap(),
        "variax=skip\npodxt=skip\n"
    );
    assert!(app.startup_backup_choices(folder.path()).is_empty());
    assert!(!app.picker.is_open() && app.backup_rx.is_none());
    drop(guard);
    let rows = fs::read_to_string(log.status().path.unwrap()).unwrap();
    assert_eq!(rows.matches("\"phase\":\"startup_offer\"").count(), 2);
    assert_eq!(rows.matches("\"phase\":\"startup_choice\"").count(), 2);
}

#[cfg(all(feature = "usb", any(target_os = "linux", target_os = "macos")))]
#[test]
fn startup_backup_selects_one_family_shows_progress_and_result_and_offers_a_late_guitar() {
    let folder = tempfile::tempdir().unwrap();
    let (ctx, mut app, source) = fixture();
    source.usb(true, false);
    tick(&ctx, &mut app);
    let relay = app.detection.as_ref().unwrap().attachment_key("8-2.1");
    source.finish(relay, SimulatedGuitar::Silent);
    tick(&ctx, &mut app);
    app.defaults.preferences = Some(folder.path().join("editor-preferences.txt"));
    app.backup_root = Some(folder.path().join("Documents/Rig Check/backup"));
    app.startup_backup_enabled = true;
    startup_backup_frame(&ctx, &mut app, vec![]);
    let output = startup_backup_frame(&ctx, &mut app, vec![]);
    assert!(has_label(&output.shapes, "PODxt Live"));
    assert!(!has_label(&output.shapes, "Variax"));
    click_startup_backup(&ctx, &mut app, "podxt");
    assert!(!app.startup_backup[0].checked);
    click_startup_backup(&ctx, &mut app, "startup-backup-yes");
    assert!(!app.picker.is_open());
    assert!(!variax_workbench::startup_backup_decided_in(
        folder.path(),
        app.backup_root.as_deref(),
        "podxt",
    ));
    click_startup_backup(&ctx, &mut app, "podxt");

    let backup_root = app.backup_root.clone().unwrap();
    let path = backup_root.join("podxt-library");
    let receipt = serde_json::from_value(serde_json::json!({
        "folder": path.as_os_str(), "completed_at": std::time::UNIX_EPOCH,
        "firmware": "3.01", "product_id": 0, "midi_device": std::ffi::OsStr::new("fixture"),
        "manifest_verified_files": 299
    }))
    .unwrap();
    let (release, wait) = std::sync::mpsc::channel();
    app.device_check_backup_fixture = Some(Box::new(move |choice, path, tx| {
        assert_eq!(choice, BackupChoice::Podxt);
        assert_eq!(path, backup_root);
        tx.send(DeviceOperationEvent::Progress(
            "PODxt Live 285 of 299. FX setup 50.".into(),
        ))
        .unwrap();
        wait.recv().unwrap();
        Ok(BackupResult::Podxt {
            backup: receipt,
            notice: "Stored entries read: 299 of 299.".into(),
        })
    }));
    click_startup_backup(&ctx, &mut app, "startup-backup-yes");
    assert!(!app.picker.is_open());
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let output = startup_backup_frame(&ctx, &mut app, vec![]);
        if has_label(&output.shapes, "PODxt Live 285 of 299. FX setup 50.") {
            break;
        }
        assert!(Instant::now() < deadline, "missing backup progress");
        std::thread::yield_now();
    }
    release.send(()).unwrap();
    while app.backup_rx.is_some() {
        assert!(Instant::now() < deadline, "missing backup result");
        startup_backup_frame(&ctx, &mut app, vec![]);
        std::thread::yield_now();
    }
    let output = startup_backup_frame(&ctx, &mut app, vec![]);
    assert!(has_label(&output.shapes, "PODxt Live backup succeeded."));
    assert!(has_label(
        &output.shapes,
        "Stored entries read: 299 of 299."
    ));
    assert!(has_label(&output.shapes, &path.display().to_string()));
    assert!(has_label(&output.shapes, "Reveal folder"));
    click_startup_backup(&ctx, &mut app, "backup-done");

    let parent = entries(&app)[0].2.device.key.attachment.clone();
    assert!(app.startup_backup_run.is_none());
    source.notice(&parent, SimulatedNotice::Connected);
    source.guitar(parent);
    tick(&ctx, &mut app);
    startup_backup_frame(&ctx, &mut app, vec![]);
    let output = startup_backup_frame(&ctx, &mut app, vec![]);
    assert!(has_label(&output.shapes, "Variax"));
    assert!(!has_label(&output.shapes, "PODxt Live"));
    assert_eq!(app.startup_backup.len(), 1);
}

#[cfg(all(feature = "usb", any(target_os = "linux", target_os = "macos")))]
#[test]
fn combined_startup_backup_keeps_partial_failure_and_continues_to_other_family() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().join("Documents/Rig Check/backup");
    let partial = root.join("variax-INCOMPLETE");
    let complete = root.join("podxt-library");
    fs::create_dir_all(&partial).unwrap();
    let (ctx, mut app, source) = fixture();
    source.usb(true, false);
    tick(&ctx, &mut app);
    let parent = entries(&app)[0].2.device.key.attachment.clone();
    source.guitar(parent);
    tick(&ctx, &mut app);
    app.defaults.preferences = Some(folder.path().join("editor-preferences.txt"));
    app.backup_root = Some(root.clone());
    app.startup_backup_enabled = true;
    startup_backup_frame(&ctx, &mut app, vec![]);
    let offered = startup_backup_frame(&ctx, &mut app, vec![]);
    assert!(has_label(&offered.shapes, "Variax"));
    assert!(has_label(&offered.shapes, "PODxt Live"));

    let (first_release, first_wait) = std::sync::mpsc::channel();
    let first_path = partial.clone();
    app.device_check_backup_fixture = Some(Box::new(move |choice, _, tx| {
        assert_eq!(choice, BackupChoice::Variax);
        tx.send(DeviceOperationEvent::Progress(
            "Variax 48 of 60. Reso 3.".into(),
        ))
        .unwrap();
        first_wait.recv().unwrap();
        tx.send(DeviceOperationEvent::Saved(first_path)).unwrap();
        Err("Presets read: 48 of 60. The guitar stopped replying.".into())
    }));
    click_startup_backup(&ctx, &mut app, "startup-backup-yes");
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let frame = startup_backup_frame(&ctx, &mut app, vec![]);
        if has_label(&frame.shapes, "Variax 48 of 60. Reso 3.") {
            break;
        }
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    }
    let receipt = serde_json::from_value(serde_json::json!({
        "folder": complete.as_os_str(), "completed_at": std::time::UNIX_EPOCH,
        "firmware": "3.01", "product_id": 0, "midi_device": std::ffi::OsStr::new("fixture"),
        "manifest_verified_files": 299
    }))
    .unwrap();
    let (second_release, second_wait) = std::sync::mpsc::channel();
    app.device_check_backup_fixture = Some(Box::new(move |choice, _, tx| {
        assert_eq!(choice, BackupChoice::Podxt);
        tx.send(DeviceOperationEvent::Progress(
            "PODxt Live 285 of 299. FX setup 50.".into(),
        ))
        .unwrap();
        second_wait.recv().unwrap();
        Ok(BackupResult::Podxt {
            backup: receipt,
            notice: "Stored entries read: 299 of 299.".into(),
        })
    }));
    first_release.send(()).unwrap();
    loop {
        let frame = startup_backup_frame(&ctx, &mut app, vec![]);
        if has_label(&frame.shapes, "PODxt Live 285 of 299. FX setup 50.") {
            assert!(has_label(&frame.shapes, "Variax backup failed."));
            assert_eq!(
                app.backup_results[0].detail,
                "Presets read: 48 of 60. The guitar stopped replying."
            );
            assert_eq!(app.backup_results[0].folder.as_ref(), Some(&partial));
            break;
        }
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    }
    second_release.send(()).unwrap();
    while app.backup_rx.is_some() {
        assert!(Instant::now() < deadline);
        startup_backup_frame(&ctx, &mut app, vec![]);
        std::thread::yield_now();
    }
    for _ in 0..4 {
        startup_backup_frame(&ctx, &mut app, vec![]);
    }
    let result = startup_backup_frame(&ctx, &mut app, vec![]);
    assert!(has_label(&result.shapes, "Variax backup failed."));
    assert!(has_label(
        &result.shapes,
        "Presets read: 48 of 60. The guitar stopped replying."
    ));
    assert!(has_label(&result.shapes, &partial.display().to_string()));
    assert!(!has_label(&result.shapes, "Variax backup succeeded."));
    assert!(has_label(&result.shapes, "PODxt Live backup succeeded."));
    assert!(has_label(
        &result.shapes,
        "Stored entries read: 299 of 299."
    ));
    assert!(has_label(&result.shapes, &complete.display().to_string()));
    assert!(has_label(&result.shapes, "Reveal folder"));
    assert!(!app.picker.is_open());

    // A fresh launch rechecks actual backups: the partial and synthetic
    // receipt are not verified manifests.
    let (next_ctx, mut next, next_source) = fixture();
    next_source.usb(true, false);
    tick(&next_ctx, &mut next);
    let parent = entries(&next)[0].2.device.key.attachment.clone();
    next_source.guitar(parent);
    tick(&next_ctx, &mut next);
    next.defaults.preferences = Some(folder.path().join("editor-preferences.txt"));
    next.backup_root = Some(root.clone());
    next.startup_backup_enabled = true;
    startup_backup_frame(&next_ctx, &mut next, vec![]);
    let reopened = startup_backup_frame(&next_ctx, &mut next, vec![]);
    assert!(has_label(&reopened.shapes, "Variax"));
    assert!(has_label(&reopened.shapes, "PODxt Live"));
    click_startup_backup(&next_ctx, &mut next, "podxt");
    next.device_check_backup_fixture = Some(Box::new(|choice, _, _| {
        assert_eq!(choice, BackupChoice::Variax);
        Err("Still incomplete.".into())
    }));
    click_startup_backup(&next_ctx, &mut next, "startup-backup-yes");
    while next.backup_rx.is_some()
        || next
            .startup_backup_run
            .as_ref()
            .is_some_and(|run| !run.remaining.is_empty())
    {
        assert!(Instant::now() < deadline);
        startup_backup_frame(&next_ctx, &mut next, vec![]);
        std::thread::yield_now();
    }
    let (last_ctx, mut last, last_source) = fixture();
    last_source.usb(true, false);
    tick(&last_ctx, &mut last);
    let parent = entries(&last)[0].2.device.key.attachment.clone();
    last_source.guitar(parent);
    tick(&last_ctx, &mut last);
    last.defaults.preferences = Some(folder.path().join("editor-preferences.txt"));
    last.backup_root = Some(root);
    last.startup_backup_enabled = true;
    startup_backup_frame(&last_ctx, &mut last, vec![]);
    let reopened = startup_backup_frame(&last_ctx, &mut last, vec![]);
    assert!(has_label(&reopened.shapes, "Variax"));
    assert!(!has_label(&reopened.shapes, "PODxt Live"));
    assert_eq!(last.startup_backup.len(), 1);
}

#[cfg(all(feature = "usb", any(target_os = "linux", target_os = "macos")))]
#[test]
fn device_check_shows_backup_progress_and_failure_with_the_partial_folder() {
    let folder = tempfile::tempdir().unwrap();
    let (ctx, mut app, _) = fixture();
    let path = folder.path().join("variax-INCOMPLETE");
    let partial = path.clone();
    app.device_check_open = true;
    app.dialogs = Box::new(FakeDialogs {
        folder: [Some(folder.path().into())].into(),
        ..Default::default()
    });
    let (release, wait) = std::sync::mpsc::channel();
    app.device_check_backup_fixture = Some(Box::new(move |choice, _, tx| {
        assert_eq!(choice, BackupChoice::Variax);
        tx.send(DeviceOperationEvent::Progress(
            "Variax 48 of 60. Reso 3.".into(),
        ))
        .unwrap();
        wait.recv().unwrap();
        tx.send(DeviceOperationEvent::Saved(partial)).unwrap();
        Err("Presets read: 48 of 60. The guitar stopped replying.".into())
    }));
    app.start_backup(&ctx, BackupChoice::Variax, true);
    app.poll_picker(&ctx);
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        frame(&ctx, &mut app, vec![]);
        if app.device_check_visible.contains("Variax 48 of 60.") {
            break;
        }
        assert!(Instant::now() < deadline, "missing Device Check progress");
        std::thread::yield_now();
    }
    release.send(()).unwrap();
    while app.backup_rx.is_some() {
        assert!(Instant::now() < deadline, "missing backup failure");
        frame(&ctx, &mut app, vec![]);
        std::thread::yield_now();
    }
    assert!(app.device_check_visible.contains("Variax backup failed."));
    assert!(
        app.device_check_visible
            .contains("The guitar stopped replying.")
    );
    assert!(app.device_check_visible.contains(path.to_str().unwrap()));
}

#[cfg(feature = "usb")]
#[test]
fn retry_guitar_stays_in_place_while_a_known_loss_is_checked() {
    use super::super::shell_tests::session_log::shell_records;
    use variax_workbench::session_log::{SessionLog, Severity};
    let StartupRig {
        ctx,
        mut app,
        source,
        ..
    } = completed_startup_rig();
    let logs = tempfile::tempdir().unwrap();
    let (log, guard) =
        SessionLog::open_lossless_for_test(Some(logs.path().into()), Severity::Trace);
    app.session_log_panel.use_log(log.clone());
    let parent = entries(&app)[1].2.device.key.attachment.clone();
    let private_path = parent.path.clone();
    simulate_guitar_poll(&ctx, &mut app, &source, &parent, SimulatedGuitar::Silent);
    app.tabs.active = None;
    app.connections.dismiss();
    let lost = frame(&ctx, &mut app, vec![]);
    assert!(has_label(&lost.shapes, "Retry guitar connection"));
    let before = home_retry_rect(&ctx);
    let route = app
        .connection_inventory
        .guitar_retry_routes()
        .next()
        .unwrap();
    assert!(route.refresh_guitar);

    detection_button(&ctx, &mut app, "retry-guitar");
    for _ in 0..3 {
        let checking = frame(&ctx, &mut app, vec![]);
        assert!(has_label(&checking.shapes, "Retry guitar connection"));
        assert_eq!(home_retry_rect(&ctx), before);
        let route = app
            .connection_inventory
            .guitar_retry_routes()
            .next()
            .unwrap();
        assert!(!route.refresh_guitar);
    }
    source.guitar(parent);
    tick(&ctx, &mut app);
    let recovered = frame(&ctx, &mut app, vec![]);
    assert!(!has_label(&recovered.shapes, "Retry guitar connection"));
    drop(app);
    drop(guard);
    let text = fs::read_to_string(log.status().path.unwrap()).unwrap();
    assert!(
        shell_records(&text)
            .iter()
            .any(|record| record["action"]["id"] == "retry_guitar")
    );
    assert!(!text.contains(&private_path));
}

#[cfg(all(feature = "usb", target_os = "linux"))]
#[test]
fn unverified_real_variax_tab_closes_after_fake_follow_release() {
    let (ctx, mut app, source, _) = startup_with_pod_and_no_guitar(None);
    let parent = app.detection.as_ref().unwrap().attachment_key("8-2.1");
    enable_frame_guitar_reader(&ctx);
    app.refresh_guitar(&ctx, &parent);
    source.guitar(parent.clone());
    tick(&ctx, &mut app);
    finish_frame_guitar_download(&ctx, &mut app);
    let guitar_tab = app.test_editor_id::<VariaxEditor>();
    app.tabs.active = Some(guitar_tab);
    app.connections.dismiss();
    app.variax_mut().use_fake_follow_for_shell_test();
    frame(&ctx, &mut app, vec![]);
    assert!(app.variax().fake_follow_is_enabled());
    simulate_guitar_poll(&ctx, &mut app, &source, &parent, SimulatedGuitar::Silent);
    assert!(
        app.tabs.entries[app.tabs.index(guitar_tab).unwrap()]
            .device
            .as_ref()
            .unwrap()
            .verified_attachment()
            .is_none()
    );
    app.close_tab(guitar_tab, &ctx);
    let deadline = Instant::now() + Duration::from_secs(5);
    while app.tabs.index(guitar_tab).is_some() {
        assert!(Instant::now() < deadline, "fake follow did not release");
        frame(&ctx, &mut app, vec![]);
        std::thread::yield_now();
    }
}

#[cfg(all(feature = "usb", target_os = "linux"))]
#[test]
fn active_variax_follow_keeps_retry_stable_during_guitar_checks() {
    let (ctx, mut app, source, _) = startup_with_pod_and_no_guitar(None);
    let parent = app.detection.as_ref().unwrap().attachment_key("8-2.1");
    enable_frame_guitar_reader(&ctx);
    app.refresh_guitar(&ctx, &parent);
    source.guitar(parent.clone());
    tick(&ctx, &mut app);
    finish_frame_guitar_download(&ctx, &mut app);
    let guitar_tab = app.test_editor_id::<VariaxEditor>();
    app.tabs.active = Some(guitar_tab);
    app.connections.dismiss();
    app.variax_mut().use_fake_follow_for_shell_test();
    let connected = frame(&ctx, &mut app, vec![]);
    assert!(has_label(&connected.shapes, "Follow selector"));
    assert!(app.variax().fake_follow_is_enabled());

    simulate_guitar_poll(&ctx, &mut app, &source, &parent, SimulatedGuitar::Silent);
    let lost = frame(&ctx, &mut app, vec![]);
    assert_eq!(app.tabs.active, Some(guitar_tab));
    assert!(app.variax().test_follow_is_enabled());
    assert!(!has_label(&lost.shapes, "Retry guitar connection"));
    assert!(
        app.connection_inventory
            .guitar_retry_routes()
            .next()
            .unwrap()
            .refresh_guitar
    );

    let (started_tx, started_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let release_rx = std::sync::Mutex::new(release_rx);
    let service = app
        .detection
        .take()
        .unwrap()
        .with_fixture_worker(std::sync::Arc::new(move |job, _, _, _| {
            if job.kind == super::super::detection::SimulatedJobKind::Listen {
                return SimulatedOutcome::Notices(Vec::new());
            }
            assert_eq!(
                job.kind,
                super::super::detection::SimulatedJobKind::PollLinuxGuitar
            );
            started_tx.send(()).unwrap();
            release_rx
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(5))
                .unwrap();
            SimulatedOutcome::Finished {
                pod_firmware: Some("3.01"),
                guitar: SimulatedGuitar::Verified("3.10"),
            }
        }));
    app.detection = Some(service);
    app.detection
        .as_mut()
        .unwrap()
        .make_linux_guitar_poll_due(&parent);
    tick(&ctx, &mut app);
    let deadline = Instant::now() + Duration::from_secs(3);
    while started_rx.try_recv().is_err() {
        assert!(Instant::now() < deadline, "background check did not start");
        frame(&ctx, &mut app, vec![]);
        std::thread::yield_now();
    }
    for _ in 0..3 {
        let checking = frame(&ctx, &mut app, vec![]);
        assert_eq!(app.tabs.active, Some(guitar_tab));
        assert!(app.variax().test_follow_is_enabled());
        assert!(!has_label(&checking.shapes, "Retry guitar connection"));
        assert!(
            !app.connection_inventory
                .guitar_retry_routes()
                .next()
                .unwrap()
                .refresh_guitar
        );
    }
    release_tx.send(()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    while app
        .connection_inventory
        .guitar_retry_routes()
        .next()
        .is_some()
    {
        assert!(Instant::now() < deadline, "background check did not finish");
        tick(&ctx, &mut app);
        std::thread::yield_now();
    }
    let recovered = frame(&ctx, &mut app, vec![]);
    assert_eq!(app.tabs.active, Some(guitar_tab));
    assert!(app.variax().test_follow_is_enabled());
    assert!(!has_label(&recovered.shapes, "Retry guitar connection"));
}

#[cfg(feature = "usb")]
#[test]
fn mac_silent_timed_check_keeps_pod_and_editor_document_then_reverifies() {
    let mut rig = startup_rig_with_log_and_registry(None, Some(30));
    rig.pod.borrow_mut().update = Some(tabs::SyncUpdate::Finished(Ok(())));
    frame(&rig.ctx, &mut rig.app, vec![]);
    frame(&rig.ctx, &mut rig.app, vec![]);
    rig.guitar.borrow_mut().update = Some(tabs::SyncUpdate::Finished(Ok(())));
    frame(&rig.ctx, &mut rig.app, vec![]);
    click_sync_label(&rig.ctx, &mut rig.app, "PODxt Live Connected");
    rig.app.connections.dismiss();
    let guitar_tab = entries(&rig.app)[1].1;
    let pod_tab = entries(&rig.app)[0].1;
    let key = entries(&rig.app)[1].2.device.key.clone();
    rig.guitar.borrow_mut().gain = 7;
    let active = rig.app.tabs.active;
    let devices = rig
        .app
        .detection
        .as_mut()
        .unwrap()
        .simulate_mac_timed_result(
            &key.attachment,
            SimulatedGuitar::Silent,
            registry::DEVICE_PROFILES,
        );
    assert!(devices.iter().any(|device| device.key.family_id == "podxt"
        && device.support == DeviceSupport::Verified("3.01")));
    assert!(
        !devices
            .iter()
            .any(|device| device.key.family_id == "variax")
    );
    rig.app.reconcile_connection_inventory(&devices);
    rig.app
        .tabs
        .reconcile_devices(devices, registry::FAMILIES, &rig.app.defaults)
        .unwrap();
    frame(&rig.ctx, &mut rig.app, vec![]);
    assert_eq!(entries(&rig.app)[0].1, pod_tab);
    assert_eq!(entries(&rig.app)[1].1, guitar_tab);
    assert!(entries(&rig.app)[1].2.verified_attachment().is_none());
    assert_eq!(rig.guitar.borrow().gain, 7);
    let devices = rig
        .app
        .detection
        .as_mut()
        .unwrap()
        .simulate_mac_timed_result(
            &key.attachment,
            SimulatedGuitar::Verified("3.10"),
            registry::DEVICE_PROFILES,
        );
    rig.app.reconcile_connection_inventory(&devices);
    rig.app
        .tabs
        .reconcile_devices(devices, registry::FAMILIES, &rig.app.defaults)
        .unwrap();
    frame(&rig.ctx, &mut rig.app, vec![]);
    assert_eq!(entries(&rig.app)[1].1, guitar_tab);
    assert!(entries(&rig.app)[1].2.verified_attachment().is_some());
    assert_eq!(rig.app.tabs.active, active);
    assert_eq!(rig.guitar.borrow().gain, 7);
    assert_eq!(rig.guitar.borrow().starts, 1);
}

#[test]
fn workbench_hd_info_tracks_fake_passive_inventory_and_removal() {
    use variax_workbench::workbench_hd_device_info::Interface;
    let (ctx, mut app, source) = fixture();
    let mut usb = SyntheticSysfs::new();
    usb.add_device("8-5", 0x0e41, 0x4159, "fixture", &[]);
    source.0.borrow_mut().usb = usb.usb_devices().unwrap();
    app.poll_detection(&ctx);
    let info = app.detection.as_ref().unwrap().workbench_hd_observation();
    assert_eq!(info.interface, Some(Interface::PodHd500x));
    assert_eq!(info.product, None);
    assert_eq!(info.firmware, None);
    source.0.borrow_mut().usb.clear();
    app.next_detection = Instant::now();
    app.poll_detection(&ctx);
    assert_eq!(
        app.detection
            .as_ref()
            .unwrap()
            .workbench_hd_observation()
            .interface,
        None
    );
}

#[cfg(all(feature = "usb", target_os = "linux"))]
#[test]
fn guitar_loss_before_host_replug_keeps_library_current() {
    let temp = tempfile::tempdir().unwrap();
    let (ctx, mut app, source, _) =
        startup_with_pod_and_no_guitar(Some(temp.path().join("preferences")));
    let old_relay = app.detection.as_ref().unwrap().attachment_key("8-2.1");
    enable_frame_guitar_reader(&ctx);
    source.guitar(old_relay.clone());
    app.detection
        .as_mut()
        .unwrap()
        .make_linux_guitar_poll_due(&old_relay);
    tick(&ctx, &mut app);
    finish_frame_guitar_download(&ctx, &mut app);
    let guitar_tab = app.test_editor_id::<VariaxEditor>();
    let key = app.tabs.entries[app.tabs.index(guitar_tab).unwrap()]
        .device
        .as_ref()
        .unwrap()
        .device
        .key
        .clone();
    app.apply_device_event(guitar_tab, tabs::DeviceEvent::GuitarDisconnected(key));
    source.usb(false, false);
    tick(&ctx, &mut app);
    source.usb(true, false);
    tick(&ctx, &mut app);
    let new_relay = app.detection.as_ref().unwrap().attachment_key("8-2.1");
    source.guitar(new_relay);
    tick(&ctx, &mut app);
    app.tabs.active = None;
    let view = frame(&ctx, &mut app, vec![]);
    assert!(!has_label(
        &view.shapes,
        "Earlier session library · source guitar unverified"
    ));
}

#[cfg(feature = "usb")]
#[test]
fn parked_guitar_loss_before_usb_return_reuses_the_library() {
    let temp = tempfile::tempdir().unwrap();
    let StartupRig {
        ctx,
        mut app,
        source,
        ..
    } = completed_startup_rig();
    app.defaults.preferences = Some(temp.path().join("preferences"));
    let (_, guitar_tab, device) = entries(&app)[1];
    let relay = device.device.key.attachment.clone();
    click_tab_close(&ctx, &mut app, guitar_tab);
    source.notice(&relay, SimulatedNotice::Disconnected);
    tick(&ctx, &mut app);
    source.usb(false, false);
    tick(&ctx, &mut app);
    source.usb(true, false);
    tick(&ctx, &mut app);
    let new_relay = app.detection.as_ref().unwrap().attachment_key("8-2.1");
    source.guitar(new_relay);
    tick(&ctx, &mut app);
    app.tabs.active = None;
    let view = frame(&ctx, &mut app, vec![]);
    assert!(!has_label(
        &view.shapes,
        "Earlier session library · source guitar unverified"
    ));
}
