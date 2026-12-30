use super::*;
use crate::{
    bundle::BundleFile,
    cli_device::variax_sync::parse,
    document::EditorDocument,
    preset::PresetFile,
    variax_device_sync::{Action, Rows, Variax500Paths, decode_model},
};
use line6_devices::family::variax::{
    Preset,
    procedures::{self, Image},
};
use std::path::Path as FilePath;

use crate::cli_device::workflow::variax_sync::{Prepared, run, run_prepared};

#[cfg(feature = "usb")]
const BANKS_ONLY: Rows = Rows {
    models: false,
    banks: true,
};
const BRIDGE_ON: &[u8] = &[0xf0, 0, 1, 0x0c, 3, 0x23, 1, 0xf7];
const BRIDGE_OFF: &[u8] = &[0xf0, 0, 1, 0x0c, 3, 0x23, 0, 0xf7];
const HEADER: &[u8] = &[0xf0, 0, 1, 0x0c, 7, 0];

fn command(payload: &[u8]) -> Vec<u8> {
    [HEADER, payload, &[0xf7]].concat()
}

fn image(name: &str, mark: u8) -> Image {
    let mut image = [0; procedures::PROGRAM_BYTES];
    image[0] = mark;
    let start = procedures::METADATA.start;
    image[start..start + 18].fill(b' ');
    image[start..start + name.len()].copy_from_slice(name.as_bytes());
    procedures::set_firmware_checksum(&mut image);
    image
}

fn encode(bytes: &[u8]) -> impl Iterator<Item = u8> {
    bytes
        .as_chunks::<3>()
        .0
        .iter()
        .flat_map(|&[a, b, c]| [c & 15, c >> 4, b & 15, b >> 4, a & 15, a >> 4])
}

fn read_script(script: &mut Vec<Exchange>, preset: Preset, image: &Image) {
    script.push((vec![0xc0, preset.program_number()], None));
    for start in [851usize, 883] {
        let count = 32;
        let request = command(&[
            0x3c,
            (count & 15) as u8,
            (count >> 4) as u8,
            0,
            0,
            0,
            0,
            (start & 15) as u8,
            ((start >> 4) & 15) as u8,
            (start >> 8) as u8,
            0,
            0,
            0,
        ]);
        let mut reply = vec![0xf0, 0, 1, 0x0c, 7, 4, 0x3c];
        reply.extend(encode(&image[start * 3..(start + count) * 3]));
        reply.push(0xf7);
        script.push((request, Some(reply)));
    }
}

fn wrapped(script: &mut Vec<Exchange>, payload: &[u8]) {
    script.extend([
        (HEADER.into(), None),
        (payload.into(), None),
        (vec![0xf7], None),
    ]);
}

#[cfg(feature = "usb")]
/// The name read that a 500 answers once it has written the bank name.
fn confirm_name_script(script: &mut Vec<Exchange>, field: &[u8], answered: bool) {
    wrapped(script, &[0x6d]);
    let mut reply = [0; 19];
    reply[0] = 0x6d;
    reply[1..].copy_from_slice(field);
    script.last_mut().unwrap().1 = answered.then(|| command(&reply));
}

fn enter_block(script: &mut Vec<Exchange>) {
    script.push((BRIDGE_ON.into(), None));
    wrapped(script, &[0x2a, 1]);
    wrapped(script, &[0x4c, 1]);
}

fn leave_block(script: &mut Vec<Exchange>) {
    wrapped(script, &[0x4c, 0]);
    wrapped(script, &[0x2a, 0]);
    script.push((BRIDGE_OFF.into(), None));
}

fn store_script(script: &mut Vec<Exchange>, preset: Preset, candidate: &Image, ack: bool) {
    let mut upload = vec![0x43, 4, 4, 4, 0, 0, 0];
    upload.extend(encode(candidate));
    script.extend(
        command(&upload)
            .chunks(256)
            .map(|chunk| (chunk.to_vec(), None)),
    );
    script.extend([
        (HEADER.into(), None),
        (
            vec![0x61, (preset.bank() + 1) * 5 - 1 - preset.slot()],
            None,
        ),
        (
            vec![0xf7],
            ack.then(|| vec![0xf0, 0, 1, 0x0c, 7, 4, 0x71, 0xf7]),
        ),
    ]);
}

fn request(command: W, temp: &FilePath, args: &[&str]) -> crate::cli_device::variax_sync::Request {
    let input = temp.join("draft.vwb");
    if !input.exists() {
        let mut bundle = BundleFile::new_default_bundle().unwrap();
        for slot in 0..3 {
            let mut model = PresetFile::default_legacy_model().unwrap();
            model.rename(&format!("Draft {slot}")).unwrap();
            bundle.replace(2, slot, &model).unwrap();
        }
        std::fs::write(&input, bundle.as_bytes()).unwrap();
    }
    let destination = if matches!(
        command,
        W::DeviceVariaxReadUnmodified | W::DeviceVariaxRevert
    ) {
        "output.vwb"
    } else {
        "backup"
    };
    let mut argv = vec![
        input.into_os_string(),
        temp.join(destination).into_os_string(),
    ];
    argv.extend(args.iter().map(OsString::from));
    parse(command, &argv).unwrap()
}

fn prepared_stores(request: &crate::cli_device::variax_sync::Request) -> Prepared {
    // Exercise the same admitted execution with synthetic restore and candidate
    // images. The two production switches are checked independently.
    let mut prepared = Prepared::read_draft(request).unwrap();
    let mut baselines = Vec::new();
    prepared.stores = Some(
        prepared
            .targets
            .iter()
            .map(|target| {
                let backup = image("Original", 1);
                let (bank, slot) = (
                    usize::from(target.position.bank()),
                    usize::from(target.position.slot()),
                );
                baselines.push((bank, slot, decode_model(&backup, 0x0007_0004).unwrap()));
                image(target.model.name(), 2)
            })
            .collect(),
    );
    prepared
        .document
        .accept_guitar_models(&baselines, false)
        .unwrap();
    prepared
}

fn trace() -> Trace {
    Trace::begin(Endpoint::Variax)
}

fn operation_script(prepared: &Prepared, ack: &[bool]) -> Vec<Exchange> {
    let mut script = Vec::new();
    enter_block(&mut script);
    for ((target, images), &ack) in prepared
        .targets
        .iter()
        .zip(prepared.stores.as_ref().unwrap())
        .zip(ack)
    {
        store_script(&mut script, target.position, images, ack);
        if !ack {
            break;
        }
    }
    leave_block(&mut script);
    script
}

fn route_script(mut script: Vec<Exchange>, route: RouteClass) -> Vec<Exchange> {
    if route.is_variax_usb_interface() {
        script.retain(|(request, _)| !matches!(request.as_slice(), BRIDGE_ON | BRIDGE_OFF));
    }
    script
}

#[test]
fn write_selected_and_multi_slot_sync_only_wait_for_acks() {
    let tmp = tempfile::tempdir().unwrap();
    for route in [
        RouteClass::LinuxVariaxViaPodxtUsb,
        RouteClass::LinuxVariaxUsbInterface,
        RouteClass::WindowsVariaxViaPodxtUsb,
        RouteClass::MacVariaxViaPodxtUsb,
        RouteClass::MacVariaxUsbInterface,
        RouteClass::WindowsVariaxUsbInterface,
    ] {
        for (command, args, expected) in [
            (
                W::DeviceVariaxWrite,
                &["--slot", "2", "0"][..],
                &[(2, 0)][..],
            ),
            (
                W::DeviceVariaxSync,
                &["--slot", "2", "0", "--slot", "2", "1"],
                &[(2, 0), (2, 1)],
            ),
        ] {
            let mut options = args.to_vec();
            options.extend(["--yes", "--confirm", "--json"]);
            let request = request(command, tmp.path(), &options);
            let prepared = prepared_stores(&request);
            let fake = Fake {
                guitar_route: Some(route),
                guitar_script: RefCell::new(Some(route_script(
                    operation_script(&prepared, &[true, true]),
                    route,
                ))),
                ..Default::default()
            };
            let original = std::fs::read(&request.draft).unwrap();
            let report = run_prepared(
                &request,
                prepared,
                &trace(),
                || Ok(variax_route_fixture(route)),
                &fake,
            )
            .unwrap();
            assert!(report.error.is_none(), "{report:?}");
            assert_eq!(report.units[0].state, State::Verified);
            let slots = report.units[0].variax_sync.as_ref().unwrap();
            assert_eq!(slots.verified, expected);
            assert!(slots.pending.is_empty() && !slots.store_unknown);
            assert_eq!(
                fake.closed.get(),
                if route.is_variax_usb_interface() {
                    1
                } else {
                    2
                }
            );
            assert_eq!(
                *fake.store_delays.borrow(),
                vec![Duration::from_millis(100); expected.len()]
            );
            assert_eq!(std::fs::read(&request.draft).unwrap(), original);
        }
    }
}

// Stop before ACK acceptance leaves the active slot unknown (#434).
#[test]
fn sync_stop_boundaries_classify_the_active_store_and_release_the_route() {
    use crate::variax_device_sync::{Batch, TaskPlayback, sync_with_playback};
    use line6_devices::{
        gate::Operation,
        session::{Outcome, Quiet, Session, Stage, with_observer},
    };
    use std::rc::Rc;

    let tmp = tempfile::tempdir().unwrap();
    let request = request(
        W::DeviceVariaxSync,
        tmp.path(),
        &["--slot", "2", "0", "--slot", "2", "1", "--yes", "--confirm"],
    );
    let prepared = prepared_stores(&request);
    let stores = prepared.stores.as_deref().unwrap();
    let first = &prepared.targets[0];
    let playback = TaskPlayback::prepare(None, &first.model, Some(first.position), true).unwrap();
    let bridges = fixture();
    let location = bridges[0].location.as_ref().unwrap();

    for (case, stop_stage, stop_outcome, ack, accepted) in [
        (
            "between patches",
            Stage::WaitForReply,
            Outcome::Reply,
            true,
            true,
        ),
        ("pending ACK", Stage::Poll, Outcome::NoPacket, false, false),
        ("same-poll ACK", Stage::Poll, Outcome::Packet, true, false),
    ] {
        let mut script = Vec::new();
        enter_block(&mut script);
        store_script(&mut script, first.position, &stores[0], ack);
        wrapped(&mut script, &[0x4c, 0]);
        if accepted {
            script.push((vec![0xc0, first.position.program_number()], None));
        }
        wrapped(&mut script, &[0x2a, 0]);
        script.push((BRIDGE_OFF.into(), None));

        let fake = Fake {
            guitar_script: RefCell::new(Some(script)),
            ..Default::default()
        };
        let stopped_after_polls = Rc::new(Cell::new(None));
        let polls = Rc::new(Cell::new(0));
        let observer = {
            let stopped_after_polls = Rc::clone(&stopped_after_polls);
            let polls = Rc::clone(&polls);
            Rc::new(move |event: line6_devices::session::Observation| {
                if event.request != Some(Operation::VariaxStoreRestore) {
                    return;
                }
                if event.stage == Stage::Poll
                    && matches!(event.outcome, Outcome::Packet | Outcome::NoPacket)
                {
                    polls.set(polls.get() + 1);
                }
                if event.stage == stop_stage
                    && event.outcome == stop_outcome
                    && stopped_after_polls.get().is_none()
                {
                    stopped_after_polls.set(Some(polls.get()));
                }
            })
        };
        let trace = trace();
        let report = with_observer(observer, || {
            fake.with_link(&(), location, ProductProfile::Variax600, &trace, |link| {
                verify_on(link, ProductProfile::Variax600, &|| false)?;
                let mut log = Quiet;
                let mut session = Session::new(link, &request.action, &mut log);
                Ok(sync_with_playback(
                    &mut session,
                    Batch {
                        models: &prepared.targets,
                        banks: &[],
                        stores: Some(stores),
                    },
                    Some(&playback),
                    || stopped_after_polls.get().is_some(),
                    |_| {},
                ))
            })
        })
        .unwrap();

        assert_eq!(stopped_after_polls.get(), Some(1), "{case}");
        assert_eq!(polls.get(), 1, "{case}");
        assert_eq!(report.store_unknown, !accepted, "{case}");
        if accepted {
            let [(bank, slot, _)] = report.verified.as_slice() else {
                panic!("{case}: expected only the acknowledged slot");
            };
            assert_eq!((*bank, *slot), (2, 0), "{case}");
            assert_eq!(
                report.error.as_deref(),
                Some("Cancelled remaining guitar library work."),
                "{case}"
            );
        } else {
            assert!(report.verified.is_empty(), "{case}");
            assert!(
                report.error.unwrap().contains(
                    "Cancelled while waiting for the Variax store reply. Slot state is unknown."
                ),
                "{case}"
            );
        }
        assert_eq!(fake.closed.get(), 1, "{case}: checked release");
    }
}

#[test]
fn silent_store_keeps_pending_slots_and_warning_even_if_release_fails() {
    let tmp = tempfile::tempdir().unwrap();
    let request = request(
        W::DeviceVariaxSync,
        tmp.path(),
        &[
            "--slot",
            "2",
            "0",
            "--slot",
            "2",
            "1",
            "--slot",
            "2",
            "2",
            "--yes",
            "--confirm",
        ],
    );
    for fail_release in [false, true] {
        let prepared = prepared_stores(&request);
        let fake = Fake {
            guitar_script: RefCell::new(Some(operation_script(&prepared, &[true, false]))),
            release_fails: fail_release.then_some(ProductProfile::Variax600),
            ..Default::default()
        };
        let report = run_prepared(&request, prepared, &trace(), || Ok(fixture()), &fake).unwrap();
        assert!(report.error.is_some());
        let unit = &report.units[0];
        let slots = unit.variax_sync.as_ref().unwrap();
        assert_eq!(slots.verified, [(2, 0)]);
        assert_eq!(slots.pending, [(2, 1), (2, 2)]);
        assert!(slots.store_unknown);
        assert!(
            unit.detail
                .as_ref()
                .unwrap()
                .contains("Slot state is unknown")
        );
        assert_eq!(
            unit.detail
                .as_ref()
                .unwrap()
                .contains("Checked release also failed"),
            fail_release
        );
        assert_eq!(
            unit.state,
            if fail_release {
                State::CleanupFailed
            } else {
                State::SlotStateUnknown
            }
        );
        assert!(!fake.pauses.borrow().contains(&Duration::from_secs(120)));
    }
}

#[test]
fn cli_stopped_store_keeps_prior_slots_and_draft() {
    use line6_devices::{
        gate::Operation,
        session::{Observation, Outcome, Stage, with_observer},
    };
    use std::rc::Rc;

    let tmp = tempfile::tempdir().unwrap();
    let request = request(
        W::DeviceVariaxSync,
        tmp.path(),
        &[
            "--slot",
            "2",
            "0",
            "--slot",
            "2",
            "1",
            "--slot",
            "2",
            "2",
            "--yes",
            "--confirm",
        ],
    );
    let draft = std::fs::read(&request.draft).unwrap();
    for stop_before_commit in [true, false] {
        let mut prepared = prepared_stores(&request);
        prepared.stores.as_mut().unwrap()[1] = image(prepared.targets[1].model.name(), 3);
        let script = operation_script(&prepared, &[true, !stop_before_commit]);
        let candidate = &prepared.stores.as_ref().unwrap()[1];
        let mut upload = vec![0x43, 4, 4, 4, 0, 0, 0];
        upload.extend(encode(candidate));
        let fake = Rc::new(Fake {
            cancel_on: stop_before_commit.then(|| command(&upload)[..256].to_vec()),
            guitar_script: RefCell::new(Some(script)),
            ..Default::default()
        });
        let observer = {
            let fake = Rc::clone(&fake);
            let ack_packets = Cell::new(0);
            Rc::new(move |event: Observation| {
                if event.request == Some(Operation::VariaxStoreRestore)
                    && event.stage == Stage::Poll
                    && event.outcome == Outcome::Packet
                {
                    ack_packets.set(ack_packets.get() + 1);
                    if !stop_before_commit && ack_packets.get() == 2 {
                        fake.cancelled.set(true);
                    }
                }
            })
        };
        let report = with_observer(observer, || {
            run_prepared(
                &request,
                prepared,
                &trace(),
                || Ok(fixture()),
                fake.as_ref(),
            )
        })
        .unwrap();

        let unit = &report.units[0];
        let slots = unit.variax_sync.as_ref().unwrap();
        assert_eq!(unit.state, State::SlotStateUnknown);
        assert!(unit.detail.as_deref().unwrap().contains(
            "Cancelled while waiting for the Variax store reply. Slot state is unknown."
        ));
        assert_eq!(slots.verified, [(2, 0)]);
        assert_eq!(slots.pending, [(2, 1), (2, 2)]);
        assert!(slots.store_unknown);
        assert_eq!(std::fs::read(&request.draft).unwrap(), draft);
        assert_eq!(*fake.store_delays.borrow(), [Duration::from_millis(100); 2]);
        assert_eq!(
            fake.closed.get(),
            2,
            "checked release of the bridge and guitar"
        );
    }
}

#[test]
fn read_unmodified_and_revert_save_only_verified_models_to_a_new_copy() {
    let script_for_reload = |route, request: &crate::cli_device::variax_sync::Request| {
        let mut script = Vec::new();
        enter_block(&mut script);
        read_script(&mut script, request.slots[0], &image("Original", 1));
        leave_block(&mut script);
        route_script(script, route)
    };
    for route in [
        RouteClass::LinuxVariaxViaPodxtUsb,
        RouteClass::LinuxVariaxUsbInterface,
        RouteClass::MacVariaxViaPodxtUsb,
        RouteClass::MacVariaxUsbInterface,
        RouteClass::WindowsVariaxViaPodxtUsb,
        RouteClass::WindowsVariaxUsbInterface,
    ] {
        let tmp = tempfile::tempdir().unwrap();
        for command in [W::DeviceVariaxReadUnmodified, W::DeviceVariaxRevert] {
            let request = request(
                command,
                tmp.path(),
                &["--slot", "2", "1", "--yes", "--confirm"],
            );
            let fake = Fake {
                guitar_route: Some(route),
                guitar_script: RefCell::new(Some(script_for_reload(route, &request))),
                ..Default::default()
            };
            let report = run(
                &request,
                &trace(),
                || Ok(variax_route_fixture(route)),
                &fake,
                None,
            );
            assert!(report.error.is_none(), "{report:?}");
            assert_eq!(
                report.units[0].variax_sync.as_ref().unwrap().verified,
                [(2, 1)]
            );
            assert_eq!(
                fake.closed.get(),
                if route.is_variax_usb_interface() {
                    1
                } else {
                    2
                }
            );
            let draft = EditorDocument::open(&request.draft).unwrap();
            let copy = EditorDocument::open(&request.destination).unwrap();
            assert_eq!(draft.banks().unwrap()[2].presets()[1].name(), "Draft 1");
            assert_eq!(copy.banks().unwrap()[2].presets()[1].name(), "Original");
            assert_eq!(copy.banks().unwrap()[2].presets()[0].name(), "Draft 0");

            let refused = run(
                &request,
                &trace(),
                || panic!("destination refusal before inventory"),
                &fake,
                None,
            );
            assert!(refused.error.unwrap().contains("Choose a new output path"));
            std::fs::remove_file(&request.destination).unwrap();

            let broken = Fake {
                guitar_route: Some(route),
                guitar_script: RefCell::new(Some(script_for_reload(route, &request))),
                release_fails: Some(ProductProfile::Variax600),
                ..Default::default()
            };
            let failed = run(
                &request,
                &trace(),
                || Ok(variax_route_fixture(route)),
                &broken,
                None,
            );
            assert_eq!(failed.units[0].state, State::CleanupFailed);
            assert!(!request.destination.exists());
            assert_eq!(broken.closed.get(), fake.closed.get());
            assert_eq!(
                EditorDocument::open(&request.draft)
                    .unwrap()
                    .banks()
                    .unwrap()[2]
                    .presets()[1]
                    .name(),
                "Draft 1"
            );
        }
    }
}

#[cfg(feature = "usb")]
#[test]
fn windows_standalone_status_lists_the_four_variax_library_commands() {
    let route = RouteClass::WindowsVariaxUsbInterface;
    let fake = Fake {
        guitar_route: Some(route),
        ..Default::default()
    };
    let report = invoke(W::DeviceStatus, &["variax", "--yes"], &fake, || {
        variax_route_fixture(route)
    });
    assert!(report.error.is_none(), "{report:?}");
    assert_eq!(report.units[0].state, State::Verified);
    for command in [
        "device write-to-device variax",
        "device sync variax",
        "device read-unmodified variax",
        "device revert variax",
    ] {
        assert!(report.units[0].operations.contains(&command), "{command}");
    }
    assert_eq!(fake.closed.get(), 1);
}

#[test]
fn bank_name_revert_reads_before_same_bank_models_and_saves_a_new_copy() {
    let tmp = tempfile::tempdir().unwrap();
    let request = request(
        W::DeviceVariaxRevert,
        tmp.path(),
        &["--slot", "2", "1", "--bank", "2", "--yes", "--confirm"],
    );
    let mut script = Vec::new();
    enter_block(&mut script);
    script.push((
        vec![0xc0, Preset::new(2, 0).unwrap().program_number()],
        None,
    ));
    wrapped(&mut script, &[0x6d]);
    let mut bank_reply = [0; 19];
    bank_reply[0] = 0x6d;
    bank_reply[1..11].copy_from_slice(b"Saved Bank");
    script.last_mut().unwrap().1 = Some(command(&bank_reply));
    read_script(&mut script, request.slots[0], &image("Original", 1));
    leave_block(&mut script);
    let fake = Fake {
        guitar_script: RefCell::new(Some(script)),
        ..Default::default()
    };
    let report = run(&request, &trace(), || Ok(fixture()), &fake, None);
    assert!(report.error.is_none(), "{report:?}");
    let result = report.units[0].variax_sync.as_ref().unwrap();
    assert_eq!(result.reloaded_banks, [2]);
    assert_eq!(result.verified, [(2, 1)]);
    assert!(fake.pauses.borrow().contains(&Duration::from_millis(200)));
    let draft = EditorDocument::open(&request.draft).unwrap();
    let copy = EditorDocument::open(&request.destination).unwrap();
    assert_ne!(draft.banks().unwrap()[2].name, "Saved Bank");
    assert_eq!(copy.banks().unwrap()[2].name, "Saved Bank");
    assert_eq!(copy.banks().unwrap()[2].presets()[0].name(), "Draft 0");
    assert_eq!(copy.banks().unwrap()[2].presets()[1].name(), "Original");
}

#[test]
fn bank_store_cli_accepts_no_backup_and_sends_the_original_sequence() {
    use crate::session_log::{SessionLog, Severity};

    let tmp = tempfile::tempdir().unwrap();
    let (log, guard) =
        SessionLog::open_lossless_for_test(Some(tmp.path().join("logs")), Severity::Trace);
    let trace = Trace::with_log(&log, Endpoint::Variax);
    for route in [
        RouteClass::LinuxVariaxViaPodxtUsb,
        RouteClass::WindowsVariaxViaPodxtUsb,
    ] {
        for command in [W::DeviceVariaxSync, W::DeviceVariaxWrite] {
            let template = request(command, tmp.path(), &["--bank", "2", "--yes", "--confirm"]);
            let mut args = vec![template.draft.into_os_string()];
            args.extend(["--bank", "2", "--yes", "--confirm"].map(OsString::from));
            let request = parse(command, &args).unwrap();
            assert!(request.destination.as_os_str().is_empty());
            let draft = EditorDocument::open(&request.draft).unwrap();
            let name = draft.banks().unwrap()[2].name.as_bytes();
            let mut script = Vec::new();
            enter_block(&mut script);
            script.push((
                vec![0xc0, Preset::new(2, 0).unwrap().program_number()],
                None,
            ));
            let mut frame = [0; 19];
            frame[0] = 0x6c;
            frame[1..1 + name.len()].copy_from_slice(name);
            wrapped(&mut script, &frame);
            leave_block(&mut script);
            for (fail_write, fail_release) in
                [(false, false), (true, false), (false, true), (true, true)]
            {
                let fake = Fake {
                    guitar_route: Some(route),
                    release_fails: fail_release.then_some(ProductProfile::Variax600),
                    fail_guitar_write: fail_write.then(|| frame.to_vec()),
                    guitar_script: RefCell::new(Some(script.clone())),
                    ..Default::default()
                };
                let report = run(&request, &trace, || Ok(fixture()), &fake, None);
                assert_eq!(
                    report.error.is_some(),
                    fail_write || fail_release,
                    "{report:?}"
                );
                let row = &report.units[0];
                let sync = row.variax_sync.as_ref().unwrap();
                assert_eq!(sync.bank_store_unknown, fail_write, "{report:?}");
                assert_eq!(sync.sent_banks, if fail_write { &[][..] } else { &[2][..] });
                assert_eq!(fake.closed.get(), 2);
                if fail_release {
                    assert!(
                        row.detail.as_ref().unwrap().contains("release failed"),
                        "{report:?}"
                    );
                }
                let pauses = fake.pauses.borrow();
                assert!(pauses.contains(&Duration::from_millis(200)));
                assert_eq!(
                    pauses.windows(2).any(
                        |pair| pair == [Duration::from_millis(200), Duration::from_millis(700)]
                    ),
                    !fail_write
                );
            }
        }
    }
    drop(guard);
    let text = std::fs::read_to_string(log.status().path.unwrap()).unwrap();
    assert!(text.contains(r#""operation":"BankRename""#));
}

#[test]
fn consent_refuses_before_discovery() {
    let tmp = tempfile::tempdir().unwrap();
    let fake = Fake::default();
    for flag in ["--yes", "--confirm"] {
        let request = request(
            W::DeviceVariaxReadUnmodified,
            tmp.path(),
            &["--slot", "2", "0", flag],
        );
        let report = run(
            &request,
            &trace(),
            || panic!("consent refused before inventory"),
            &fake,
            None,
        );
        assert!(report.error.unwrap().contains("declined by default"));
    }
    assert!(fake.opened.borrow().is_empty());
}

#[test]
fn wrong_bridge_or_guitar_identity_never_selects_a_slot() {
    let tmp = tempfile::tempdir().unwrap();
    let request = request(
        W::DeviceVariaxReadUnmodified,
        tmp.path(),
        &["--slot", "2", "1", "--yes", "--confirm"],
    );
    for unverified_pod in [false, true] {
        let fake = Fake {
            unverified_pod,
            unverified_guitar: !unverified_pod,
            ..Default::default()
        };
        let report = run(&request, &trace(), || Ok(fixture()), &fake, None);
        assert_eq!(report.units[0].state, State::Unverified, "{report:?}");
        assert_eq!(fake.closed.get(), if unverified_pod { 1 } else { 2 });
        assert!(!request.destination.exists());
    }
}

#[test]
fn ambiguous_guitars_require_a_logical_unit_and_cancel_releases_selected_route() {
    let tmp = tempfile::tempdir().unwrap();
    let mut request = request(
        W::DeviceVariaxRevert,
        tmp.path(),
        &["--slot", "2", "1", "--yes", "--confirm"],
    );
    let inventory = || {
        let mut bridges = fixture();
        let second = "8-2.2";
        bridges.push(Bridge {
            standalone_variax: false,
            id: second.into(),
            location: Some(Location {
                standalone_variax: false,
                path: second.into(),
                address: 8,
            }),
            detail: None,
        });
        Ok(bridges)
    };
    let fake = Fake::default();
    let report = run(&request, &trace(), inventory, &fake, None);
    assert!(report.error.unwrap().contains("specify --unit"));
    assert!(fake.opened.borrow().is_empty());
    request.unit = Some("podxt:8-2.2".into());
    let report = run(&request, &trace(), inventory, &fake, None);
    assert!(report.error.unwrap().contains("No matching device unit"));

    request.unit = Some("variax:8-2.2".into());
    let fake = Fake {
        cancel_on: Some(variax::VariaxRequest::Identity.bytes()),
        cancel_path: Some(Path::VariaxViaPodxt),
        ..Default::default()
    };
    let report = run(&request, &trace(), inventory, &fake, None);
    assert_eq!(report.units[0].state, State::Cancelled, "{report:?}");
    assert_eq!(
        *fake.opened.borrow(),
        [
            ("8-2.2".into(), ProductProfile::PodxtLive),
            ("8-2.2".into(), ProductProfile::Variax600),
        ]
    );
    assert_eq!(fake.closed.get(), 2);
    assert!(!request.destination.exists());
}

#[test]
fn parser_requires_distinct_explicit_in_range_slots() {
    for args in [
        &["draft", "backup", "--yes", "--confirm"][..],
        &["draft", "backup", "--slot", "12", "0"],
        &["draft", "backup", "--slot", "0", "5"],
        &["draft", "backup", "--slot", "0", "1", "--slot", "0", "1"],
    ] {
        let args = args.iter().map(OsString::from).collect::<Vec<_>>();
        assert!(parse(W::DeviceVariaxSync, &args).is_err());
    }
    let cancelled = parse(W::DeviceVariaxWrite, &["--cancel".into()]).unwrap();
    assert_eq!(cancelled.action, Action::WriteSelected);
    assert!(cancelled.cancel);
}

#[test]
fn sync_preflight_skips_matching_models_and_rejects_tampered_restore_images() {
    use sha2::{Digest, Sha256};
    use std::fmt::Write as _;

    let tmp = tempfile::tempdir().unwrap();
    let request = request(
        W::DeviceVariaxSync,
        tmp.path(),
        &["--slot", "2", "1", "--yes", "--confirm"],
    );
    let saved = image("Original", 1);
    let mut bundle = BundleFile::new_default_bundle().unwrap();
    bundle
        .replace(2, 1, &decode_model(&saved, 0x0007_0004).unwrap())
        .unwrap();
    std::fs::write(&request.draft, bundle.as_bytes()).unwrap();

    let mut manifest = String::new();
    let mut write = |name: &str, bytes: &[u8]| {
        let path = request.destination.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
        writeln!(manifest, "{:x}  {name}", Sha256::digest(bytes)).unwrap();
    };
    write("identity.syx", &crate::identity_stage::guitar_reply());
    for name in ["original-1.syx", "original-2.syx"] {
        write(name, b"synthetic metadata");
    }
    for bank in 0..12 {
        write(&format!("bank-names/{bank:02}.syx"), b"synthetic bank name");
    }
    let mut target_path = None;
    for preset in Preset::all() {
        let stem = line6_devices::backup::variax_preset_stem(preset);
        write(&format!("{stem}-1.syx"), b"synthetic metadata");
        write(&format!("{stem}-2.syx"), b"synthetic metadata");
        let index = (preset.bank() + 1) * 5 - 1 - preset.slot();
        let name = format!(
            "programs/{index:02}-{}-{}.bin",
            preset.bank_name().replace(' ', "_"),
            preset.slot() + 1
        );
        write(&name, &saved);
        if preset == request.slots[0] {
            target_path = Some(request.destination.join(name));
        }
    }
    std::fs::write(request.destination.join("MANIFEST.sha256"), manifest).unwrap();

    let prepared = Prepared::new(&request, Some(tmp.path()), || false).unwrap();
    assert!(prepared.targets.is_empty());
    assert!(prepared.stores.is_none());

    std::fs::write(target_path.unwrap(), b"tampered restore image").unwrap();
    let error = Prepared::new(&request, Some(tmp.path()), || false)
        .err()
        .unwrap();
    assert!(error.contains("does not match MANIFEST.sha256"));
}

#[cfg(feature = "usb")]
#[test]
fn variax_500_refuses_write_and_sync_before_mutating_the_guitar_on_all_routes() {
    let tmp = tempfile::tempdir().unwrap();
    for command in [W::DeviceVariaxWrite, W::DeviceVariaxSync] {
        let request = request(
            command,
            tmp.path(),
            &["--slot", "2", "0", "--yes", "--confirm"],
        );
        if request.action.permits_500() {
            continue;
        }
        for route in VARIAX_500_ROUTES
            .into_iter()
            .chain([RouteClass::WindowsVariaxViaPodxtUsb])
        {
            let fake = Fake {
                guitar_500_route: Some(route),
                ..Fake::default()
            };
            let report = run_prepared(
                &request,
                prepared_stores(&request),
                &Trace::begin(Endpoint::Variax),
                || Ok(variax_route_fixture(route)),
                &fake,
            )
            .unwrap();
            assert_eq!(
                report.units[0].state,
                State::Unverified,
                "{route:?}: {report:?}"
            );
            let opens = if route.is_variax_usb_interface() {
                1
            } else {
                2
            };
            assert_eq!(fake.opened.borrow().len(), opens);
            assert_eq!(fake.closed.get(), opens);
        }
    }
}

#[cfg(feature = "usb")]
#[test]
fn variax_500_sync_stores_the_bank_name_before_its_presets_on_each_route() {
    use crate::variax_device_sync::{BankTarget, Batch, sync_with_playback};

    let tmp = tempfile::tempdir().unwrap();
    let request = request(
        W::DeviceVariaxSync,
        tmp.path(),
        &["--slot", "2", "0", "--slot", "2", "1", "--yes", "--confirm"],
    );
    let prepared = prepared_stores(&request);
    let stores = prepared.stores.as_deref().unwrap();
    let bank = BankTarget {
        bank: 2,
        name: "Synced bank".into(),
    };
    let position = Preset::new(bank.bank, 0).unwrap();
    let mut name_frame = [0; 19];
    name_frame[0] = 0x6c;
    name_frame[1..1 + bank.name.len()].copy_from_slice(bank.name.as_bytes());

    for route in VARIAX_500_ROUTES {
        for first_ack in [false, true] {
            let mut script = Vec::new();
            enter_block(&mut script);
            script.push((vec![0xc0, position.program_number()], None));
            wrapped(&mut script, &name_frame);
            confirm_name_script(&mut script, &name_frame[1..], true);
            store_script(
                &mut script,
                prepared.targets[0].position,
                &stores[0],
                first_ack,
            );
            if first_ack {
                store_script(&mut script, prepared.targets[1].position, &stores[1], true);
            }
            leave_block(&mut script);
            let fake = Fake {
                guitar_500_route: Some(route),
                guitar_script: RefCell::new(Some(route_script(script, route))),
                ..Fake::default()
            };
            let inventory = variax_route_fixture(route);
            let location = inventory[0].location.as_ref().unwrap();
            let trace = trace();
            let report = fake
                .with_link(&(), location, ProductProfile::Variax600, &trace, |link| {
                    let mut log = Quiet;
                    let mut session = Session::new(link, &Action::Sync, &mut log);
                    let identified = procedures::identify_reported(&mut session).unwrap();
                    let identity = &identified.identity;
                    assert!(procedures::is_variax_500_read_only_identity(identity));
                    Ok(sync_with_playback(
                        &mut session,
                        Batch {
                            models: &prepared.targets,
                            banks: std::slice::from_ref(&bank),
                            stores: Some(stores),
                        },
                        None,
                        || false,
                        |_| {},
                    ))
                })
                .unwrap();

            assert_eq!(report.sent_banks, [bank.bank], "{route:?}");
            assert_eq!(
                report.verified.len(),
                if first_ack { 2 } else { 0 },
                "{route:?}"
            );
            assert_eq!(report.store_unknown, !first_ack, "{route:?}");
            assert_eq!(report.error.is_some(), !first_ack, "{route:?}");
            assert_eq!(fake.closed.get(), 1, "{route:?}");
        }
    }
}

#[cfg(feature = "usb")]
#[test]
fn variax_500_bank_names_use_the_shared_messages_and_timing_on_each_route() {
    use crate::variax_device_sync::{BankTarget, Batch, sync_with_playback};

    let target = BankTarget {
        bank: 2,
        name: "123456789012345678".into(),
    };
    let position = Preset::new(target.bank, 0).unwrap();
    for route in VARIAX_500_ROUTES {
        for action in [Action::ReadUnmodified, Action::WriteSelected] {
            let mut script = Vec::new();
            enter_block(&mut script);
            script.push((vec![0xc0, position.program_number()], None));
            if action.writes() {
                let frame = [&[0x6c], target.name.as_bytes()].concat();
                wrapped(&mut script, &frame);
            } else {
                wrapped(&mut script, &[0x6d]);
                let reply = [&[0x6d], target.name.as_bytes()].concat();
                script.last_mut().unwrap().1 = Some(command(&reply));
            }
            leave_block(&mut script);
            let fake = Fake {
                guitar_500_route: Some(route),
                guitar_script: RefCell::new(Some(route_script(script, route))),
                ..Fake::default()
            };
            let inventory = variax_route_fixture(route);
            let location = inventory[0].location.as_ref().unwrap();
            let report = fake
                .with_link(&(), location, ProductProfile::Variax600, &trace(), |link| {
                    let identity = verify_on(link, ProductProfile::Variax600, &|| false)?;
                    assert!(procedures::is_variax_500_read_only_identity(&identity));
                    assert_eq!(
                        action.check_identity(&identity, None, BANKS_ONLY).is_ok(),
                        action.permits_500_bank_names()
                    );
                    let mut log = Quiet;
                    let mut session = Session::new(link, &action, &mut log);
                    Ok(sync_with_playback(
                        &mut session,
                        Batch {
                            models: &[],
                            banks: std::slice::from_ref(&target),
                            stores: action.writes().then_some(&[]),
                        },
                        None,
                        || false,
                        |_| {},
                    ))
                })
                .unwrap();
            assert!(report.error.is_none(), "{route:?}: {:?}", report.error);
            let pauses = fake.pauses.borrow();
            if action.writes() {
                assert_eq!(report.sent_banks, [target.bank]);
                assert!(
                    pauses.ends_with(&[Duration::from_millis(200), Duration::from_millis(700)])
                );
            } else {
                assert_eq!(
                    report.bank_names,
                    [(usize::from(target.bank), target.name.clone())]
                );
                assert!(pauses.ends_with(&[Duration::from_millis(200)]));
            }
            assert_eq!(fake.closed.get(), 1);
        }
    }
}

#[cfg(feature = "usb")]
const OPEN_500: Variax500Paths = Variax500Paths {
    write: true,
    sync: true,
    bank_names: true,
};

/// Opens for one 500 run: the PODxt Live bridge, when the route has one, and
/// the guitar.
#[cfg(feature = "usb")]
fn opens(route: RouteClass) -> usize {
    if route.is_variax_usb_interface() {
        1
    } else {
        2
    }
}

#[test]
fn variax_500_rows_need_every_path_they_use() {
    let rows = |models, banks| Rows { models, banks };
    let paths = |write, sync, bank_names| Variax500Paths {
        write,
        sync,
        bank_names,
    };
    for (paths, action, rows, admitted) in [
        (
            paths(false, false, false),
            Action::ReadUnmodified,
            rows(true, false),
            false,
        ),
        (
            paths(true, false, false),
            Action::ReadUnmodified,
            rows(true, false),
            true,
        ),
        (
            paths(false, true, false),
            Action::ReadUnmodified,
            rows(true, false),
            true,
        ),
        (
            paths(false, false, true),
            Action::ReadUnmodified,
            rows(true, false),
            false,
        ),
        (
            paths(false, false, true),
            Action::ReadUnmodified,
            rows(false, true),
            true,
        ),
        (
            paths(true, false, false),
            Action::WriteSelected,
            rows(true, true),
            false,
        ),
        (
            paths(true, false, true),
            Action::WriteSelected,
            rows(true, true),
            true,
        ),
        (
            paths(true, true, true),
            Action::WriteSelected,
            rows(false, false),
            false,
        ),
        (
            paths(false, true, false),
            Action::WriteSelected,
            rows(true, false),
            false,
        ),
        (
            paths(true, false, true),
            Action::Sync,
            rows(true, true),
            false,
        ),
        (
            paths(false, true, false),
            Action::Sync,
            rows(true, true),
            true,
        ),
    ] {
        assert_eq!(
            paths.with(|| action.permits_500_rows(rows)),
            admitted,
            "{paths:?} {action:?} {rows:?}"
        );
    }
    // Outside the test scope the shipped switches apply again.
    assert_eq!(
        Variax500Paths::current().write,
        !crate::hardware_gates::VARIAX_500_WRITE_SELECTED_LOCKED
    );
}

#[cfg(feature = "usb")]
#[test]
fn variax_500_write_stores_each_position_once_at_its_own_flash_index() {
    let mut indices = std::collections::BTreeSet::new();
    for preset in Preset::all() {
        let tmp = tempfile::tempdir().unwrap();
        let (bank, slot) = (preset.bank().to_string(), preset.slot().to_string());
        let request = request(
            W::DeviceVariaxWrite,
            tmp.path(),
            &["--slot", &bank, &slot, "--yes", "--confirm"],
        );
        let prepared = prepared_stores(&request);
        let script = operation_script(&prepared, &[true]);
        let stores: Vec<_> = script
            .iter()
            .filter_map(|(bytes, _)| match bytes.as_slice() {
                [0x61, index] => Some(*index),
                _ => None,
            })
            .collect();
        assert_eq!(stores.len(), 1, "one store for {preset:?}");
        indices.insert(stores[0]);
        let route = RouteClass::WindowsVariaxUsbInterface;
        let fake = Fake {
            guitar_500_route: Some(route),
            guitar_script: RefCell::new(Some(route_script(script, route))),
            ..Fake::default()
        };
        let report = OPEN_500
            .with(|| {
                run_prepared(
                    &request,
                    prepared,
                    &trace(),
                    || Ok(variax_route_fixture(route)),
                    &fake,
                )
            })
            .unwrap();
        assert!(report.error.is_none(), "{preset:?}: {report:?}");
        let row = report.units[0].variax_sync.as_ref().unwrap();
        assert_eq!(row.verified, [(preset.bank(), preset.slot())]);
        assert!(row.pending.is_empty());
        assert_eq!(fake.closed.get(), 1);
    }
    assert_eq!(indices, (0..60).collect());
}

#[cfg(feature = "usb")]
#[test]
fn variax_500_multi_slot_write_stops_at_the_first_silent_store_on_each_route() {
    for route in VARIAX_500_ROUTES {
        for ack in [&[true, true, true][..], &[true, false][..]] {
            let tmp = tempfile::tempdir().unwrap();
            let request = request(
                W::DeviceVariaxWrite,
                tmp.path(),
                &[
                    "--slot",
                    "2",
                    "0",
                    "--slot",
                    "2",
                    "1",
                    "--slot",
                    "2",
                    "2",
                    "--yes",
                    "--confirm",
                ],
            );
            let prepared = prepared_stores(&request);
            let script = operation_script(&prepared, ack);
            let fake = Fake {
                guitar_500_route: Some(route),
                guitar_script: RefCell::new(Some(route_script(script, route))),
                ..Fake::default()
            };
            let report = OPEN_500
                .with(|| {
                    run_prepared(
                        &request,
                        prepared,
                        &trace(),
                        || Ok(variax_route_fixture(route)),
                        &fake,
                    )
                })
                .unwrap();
            let row = report.units[0].variax_sync.as_ref().unwrap();
            if ack.len() == 3 {
                assert!(report.error.is_none(), "{route:?}: {report:?}");
                assert_eq!(row.verified, [(2, 0), (2, 1), (2, 2)]);
                assert!(row.pending.is_empty());
            } else {
                assert_eq!(report.units[0].state, State::SlotStateUnknown, "{route:?}");
                assert_eq!(row.verified, [(2, 0)]);
                assert_eq!(row.pending, [(2, 1), (2, 2)]);
            }
            assert_eq!(fake.closed.get(), opens(route), "{route:?}");
        }
    }
}

#[cfg(feature = "usb")]
#[test]
fn variax_500_read_unmodified_and_revert_save_500_models_to_a_new_copy() {
    for route in VARIAX_500_ROUTES {
        for command in [W::DeviceVariaxReadUnmodified, W::DeviceVariaxRevert] {
            let tmp = tempfile::tempdir().unwrap();
            let request = request(
                command,
                tmp.path(),
                &["--slot", "2", "1", "--yes", "--confirm"],
            );
            let fake = || {
                let mut script = Vec::new();
                enter_block(&mut script);
                read_script(&mut script, request.slots[0], &image("Original", 1));
                leave_block(&mut script);
                Fake {
                    guitar_500_route: Some(route),
                    guitar_script: RefCell::new(Some(route_script(script, route))),
                    ..Default::default()
                }
            };
            let invoke = |fake: &Fake| {
                run(
                    &request,
                    &trace(),
                    || Ok(variax_route_fixture(route)),
                    fake,
                    None,
                )
            };

            let read = fake();
            let draft = std::fs::read(&request.draft).unwrap();
            let report = OPEN_500.with(|| invoke(&read));
            assert!(report.error.is_none(), "{route:?}: {report:?}");
            assert_eq!(read.closed.get(), opens(route));
            let copy = EditorDocument::open(&request.destination).unwrap();
            let model = &copy.banks().unwrap()[2].presets()[1];
            assert_eq!(model.name(), "Original");
            assert_eq!(model.device_id(), 0x0007_0000, "{route:?}");
            assert_eq!(copy.banks().unwrap()[2].presets()[0].name(), "Draft 0");
            assert_eq!(std::fs::read(&request.draft).unwrap(), draft);

            // An existing copy is never replaced.
            let saved = std::fs::read(&request.destination).unwrap();
            let unused = Fake::default();
            let refused = OPEN_500.with(|| invoke(&unused));
            assert!(refused.error.unwrap().contains("Choose a new output path"));
            assert!(unused.opened.borrow().is_empty());
            assert_eq!(std::fs::read(&request.destination).unwrap(), saved);

            // A failed checked release publishes nothing.
            std::fs::remove_file(&request.destination).unwrap();
            let mut broken = fake();
            broken.release_fails = Some(ProductProfile::Variax600);
            let failed = OPEN_500.with(|| invoke(&broken));
            assert_eq!(failed.units[0].state, State::CleanupFailed);
            assert!(!request.destination.exists());
        }
    }
}

#[cfg(feature = "usb")]
#[test]
fn a_sync_baseline_from_another_variax_is_refused_before_any_store() {
    let route = RouteClass::WindowsVariaxUsbInterface;
    let tmp = tempfile::tempdir().unwrap();
    let request = request(
        W::DeviceVariaxSync,
        tmp.path(),
        &["--slot", "2", "0", "--yes", "--confirm"],
    );
    for (baseline, admitted) in [(0x0007_0004, false), (0x0007_0000, true)] {
        let mut prepared = prepared_stores(&request);
        prepared.baseline_product = Some(baseline);
        let script = if admitted {
            route_script(operation_script(&prepared, &[true]), route)
        } else {
            Vec::new()
        };
        let fake = Fake {
            guitar_500_route: Some(route),
            guitar_script: RefCell::new(Some(script)),
            ..Fake::default()
        };
        let report = OPEN_500
            .with(|| {
                run_prepared(
                    &request,
                    prepared,
                    &trace(),
                    || Ok(variax_route_fixture(route)),
                    &fake,
                )
            })
            .unwrap();
        assert_eq!(report.error.is_none(), admitted, "{report:?}");
        if !admitted {
            assert!(
                report.units[0]
                    .detail
                    .as_deref()
                    .unwrap()
                    .contains("another Variax model")
            );
        }
        assert_eq!(fake.closed.get(), 1);
    }
}

#[cfg(feature = "usb")]
#[test]
fn variax_500_sync_command_stores_one_bank_name_and_its_preset() {
    for route in VARIAX_500_ROUTES {
        let tmp = tempfile::tempdir().unwrap();
        let request = request(
            W::DeviceVariaxSync,
            tmp.path(),
            &["--slot", "2", "0", "--bank", "2", "--yes", "--confirm"],
        );
        let prepared = prepared_stores(&request);
        let name = prepared.document.banks().unwrap()[2].name.clone();
        let mut name_frame = [0; 19];
        name_frame[0] = 0x6c;
        name_frame[1..1 + name.len()].copy_from_slice(name.as_bytes());
        let position = prepared.targets[0].position;
        let mut script = Vec::new();
        enter_block(&mut script);
        script.push((
            vec![0xc0, Preset::new(2, 0).unwrap().program_number()],
            None,
        ));
        wrapped(&mut script, &name_frame);
        confirm_name_script(&mut script, &name_frame[1..], true);
        store_script(
            &mut script,
            position,
            &prepared.stores.as_ref().unwrap()[0],
            true,
        );
        leave_block(&mut script);
        let fake = Fake {
            guitar_500_route: Some(route),
            guitar_script: RefCell::new(Some(route_script(script, route))),
            ..Fake::default()
        };
        let report = OPEN_500
            .with(|| {
                run_prepared(
                    &request,
                    prepared,
                    &trace(),
                    || Ok(variax_route_fixture(route)),
                    &fake,
                )
            })
            .unwrap();
        assert!(report.error.is_none(), "{route:?}: {report:?}");
        let row = report.units[0].variax_sync.as_ref().unwrap();
        assert_eq!(row.verified, [(2, 0)]);
        assert!(row.pending.is_empty());
        assert_eq!(fake.closed.get(), opens(route));
    }
}

/// Hardware results of 2026-12-30: a model sent after a bank name made the
/// guitar report 0x74, and after a Sync of both the selected slot held an
/// exact copy of the bank's first sound.
#[cfg(feature = "usb")]
#[test]
fn variax_500_mixed_write_never_stores_after_a_lost_upload() {
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Fault {
        SilentName,
        OtherName,
        Overflow,
    }

    for route in VARIAX_500_ROUTES {
        for fault in [Fault::SilentName, Fault::OtherName, Fault::Overflow] {
            let tmp = tempfile::tempdir().unwrap();
            let request = request(
                W::DeviceVariaxWrite,
                tmp.path(),
                &["--slot", "2", "1", "--bank", "2", "--yes", "--confirm"],
            );
            let prepared = prepared_stores(&request);
            let name = prepared.document.banks().unwrap()[2].name.clone();
            let mut name_frame = [0; 19];
            name_frame[0] = 0x6c;
            name_frame[1..1 + name.len()].copy_from_slice(name.as_bytes());
            let mut script = Vec::new();
            enter_block(&mut script);
            script.push((
                vec![0xc0, Preset::new(2, 0).unwrap().program_number()],
                None,
            ));
            wrapped(&mut script, &name_frame);
            let mut answer = [0; 18];
            answer.copy_from_slice(&name_frame[1..]);
            if fault == Fault::OtherName {
                answer[0] = b'?';
            }
            confirm_name_script(&mut script, &answer, fault != Fault::SilentName);
            if fault == Fault::Overflow {
                let mut store = Vec::new();
                store_script(
                    &mut store,
                    prepared.targets[0].position,
                    &prepared.stores.as_ref().unwrap()[0],
                    false,
                );
                // Drop the three parts of the 0x61 message.
                store.truncate(store.len() - 3);
                store.last_mut().unwrap().1 = Some(vec![0xf0, 0, 1, 0x0c, 7, 0, 0x74, 0xf7]);
                script.extend(store);
            }
            leave_block(&mut script);
            let fake = Fake {
                guitar_500_route: Some(route),
                guitar_script: RefCell::new(Some(route_script(script, route))),
                ..Fake::default()
            };
            let report = OPEN_500
                .with(|| {
                    run_prepared(
                        &request,
                        prepared,
                        &trace(),
                        || Ok(variax_route_fixture(route)),
                        &fake,
                    )
                })
                .unwrap();
            let row = report.units[0].variax_sync.as_ref().unwrap();
            assert!(row.verified.is_empty(), "{route:?} {fault:?}");
            assert_eq!(row.pending, [(2, 1)]);
            assert!(!row.store_unknown, "the slot was never written");
            let detail = &report.units[0].detail;
            let expected = match fault {
                Fault::SilentName => "Timed out waiting for the Variax bank-name reply",
                Fault::OtherName => "differs from the requested name",
                Fault::Overflow => "Nothing was stored in this slot",
            };
            assert!(
                format!("{detail:?}").contains(expected),
                "{route:?} {fault:?}: {report:?}"
            );
            assert_eq!(fake.closed.get(), opens(route));
        }
    }
}
