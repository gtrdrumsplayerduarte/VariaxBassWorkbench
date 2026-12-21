use super::*;
use line6_devices::{backup::verified_manifest_entries, family::variax::VariaxRequest};
use std::path::Path as FilePath;

mod variax_selection;

type Step = (Vec<u8>, Option<Vec<u8>>);
type ScriptedLink = (ProductProfile, Vec<Step>);

#[derive(Default)]
struct CaptureBackend {
    state: Fake,
    scripts: RefCell<VecDeque<ScriptedLink>>,
    reopened: Cell<usize>,
    variax_route: Option<RouteClass>,
    detach_after_release: Option<usize>,
    fail_release_on_close: Option<usize>,
    progress: RefCell<Vec<String>>,
    preferences: Option<std::path::PathBuf>,
}

impl CaptureBackend {
    fn new(scripts: Vec<ScriptedLink>) -> Self {
        Self {
            scripts: RefCell::new(scripts.into()),
            ..Self::default()
        }
    }

    fn assert_finished(&self, releases: usize) {
        assert!(self.scripts.borrow().is_empty());
        assert_eq!(self.state.closed.get(), releases);
    }
}

impl Backend for CaptureBackend {
    type Lease = ();

    fn begin(&self) -> Result<(), Failure> {
        Ok(())
    }

    fn backup_preferences(&self) -> Option<crate::variax_library::LibraryPreferences> {
        self.preferences
            .as_deref()
            .map(crate::variax_library::LibraryPreferences::new)
    }

    fn backup_progress(&self, line: &str) {
        self.progress.borrow_mut().push(line.into());
    }

    fn stopping(&self) -> bool {
        self.state.cancelled.get()
    }

    fn attachment_present(&self, _: &Location) -> Result<bool, String> {
        Ok(self
            .detach_after_release
            .is_none_or(|limit| self.state.closed.get() < limit))
    }

    fn before_variax_reopen(&self) {
        assert_eq!(self.state.closed.get(), 2);
        self.reopened.set(self.reopened.get() + 1);
    }

    fn with_link<T>(
        &self,
        _: &(),
        location: &Location,
        profile: ProductProfile,
        trace: &Trace,
        read: impl FnOnce(&mut dyn Link) -> Result<T, Failure>,
    ) -> Result<T, Failure> {
        let (expected, steps) = self
            .scripts
            .borrow_mut()
            .pop_front()
            .expect("unexpected open");
        assert_eq!(profile, expected);
        self.state
            .opened
            .borrow_mut()
            .push((location.path.clone(), profile));
        let path = if profile == ProductProfile::PodxtLive {
            Path::PodxtMidi
        } else {
            Path::VariaxViaPodxt
        };
        checked_link(
            Script {
                fake: &self.state,
                path,
                route: if path == Path::VariaxViaPodxt {
                    self.variax_route
                        .unwrap_or(RouteClass::LinuxVariaxViaPodxtUsb)
                } else {
                    RouteClass::Unspecified
                },
                steps: steps.into(),
                queued: None,
                elapsed: Duration::ZERO,
            },
            trace,
            read,
            |link| {
                assert!(link.steps.is_empty(), "missing requests: {:?}", link.steps);
                self.state.closed.set(self.state.closed.get() + 1);
                if self.state.release_fails == Some(profile)
                    || self.fail_release_on_close == Some(self.state.closed.get())
                {
                    Err("Fake release failed.".into())
                } else {
                    Ok(())
                }
            },
        )
    }
}

fn run_command(
    command: W,
    args: &[&str],
    backend: &CaptureBackend,
    inventory: impl FnOnce() -> Vec<Bridge>,
) -> Report {
    let args: Vec<_> = args.iter().map(OsString::from).collect();
    run(
        &parse(command, &args).unwrap(),
        &Trace::begin(Endpoint::Workbench),
        || Ok(inventory()),
        backend,
    )
}

fn backup(family: &str, root: &FilePath, backend: &CaptureBackend) -> Report {
    run_command(
        W::DeviceBackup,
        &[
            family,
            "--output",
            root.to_str().unwrap(),
            "--yes",
            "--json",
        ],
        backend,
        fixture,
    )
}

fn pod(steps: Vec<Step>) -> ScriptedLink {
    (ProductProfile::PodxtLive, steps)
}

fn guitar(steps: Vec<Step>) -> ScriptedLink {
    (ProductProfile::Variax600, steps)
}

fn pod_identity() -> Step {
    (
        podxt::PodxtRequest::Identity.bytes(),
        Some(crate::identity_stage::bridge_reply()),
    )
}

fn variax_identity() -> Step {
    (
        VariaxRequest::Identity.bytes(),
        Some(crate::identity_stage::guitar_reply()),
    )
}

fn tone_reply() -> Vec<u8> {
    let mut dump = vec![0; 168];
    dump[..7].copy_from_slice(&[0xf0, 0, 1, 0x0c, 3, 0x74, 0x0a]);
    dump[7..12].copy_from_slice(b"Stage");
    dump[167] = 0xf7;
    dump
}

fn tone() -> Step {
    (podxt::PodxtRequest::EditBuffer.bytes(), Some(tone_reply()))
}

fn pod_start() -> Vec<Step> {
    vec![
        pod_identity(),
        (
            podxt::PodxtRequest::InstalledPacks.bytes(),
            Some(vec![0xf0, 0, 1, 0x0c, 3, 0x0e, 0x0a, 0, 0xf7]),
        ),
        pod_identity(),
        tone(),
    ]
}

fn metadata_pair(name: &[u8; 3]) -> [Step; 2] {
    let mut reply = metadata_reply();
    reply[7..13].copy_from_slice(
        &crate::encode_word(u32::from_be_bytes([0, name[0], name[1], name[2]])).unwrap(),
    );
    [
        (VariaxRequest::Metadata1.bytes(), Some(reply)),
        (VariaxRequest::Metadata2.bytes(), Some(metadata_reply())),
    ]
}

fn guitar_sweep(cancel_after_first: bool) -> Vec<Step> {
    let mut steps = vec![
        variax_identity(),
        (vec![0xf0, 0, 1, 0x0c, 3, 0x23, 1, 0xf7], None),
        (VariaxRequest::SessionOn.bytes(), None),
    ];
    let original = b"004";
    steps.extend(metadata_pair(original));
    for preset in variax::Preset::all() {
        steps.push((VariaxRequest::Program(preset).bytes(), None));
        let tag = format!("{:03}", preset.program_number());
        steps.extend(metadata_pair(tag.as_bytes().try_into().unwrap()));
        if cancel_after_first {
            break;
        }
        if preset.slot() == 4 {
            let mut reply = vec![0xf0, 0, 1, 0x0c, 7, 4, 0x6d];
            reply.extend(b"Bank");
            reply.resize(25, 0);
            reply.push(0xf7);
            steps.extend([
                (vec![0xf0, 0, 1, 0x0c, 7, 0], None),
                (vec![0x6d], None),
                (vec![0xf7], Some(reply)),
            ]);
        }
    }
    steps.push((
        VariaxRequest::Program(variax::Preset::new(0, 0).unwrap()).bytes(),
        None,
    ));
    steps.extend(metadata_pair(original));
    steps.extend([
        (VariaxRequest::SessionOff.bytes(), None),
        (vec![0xf0, 0, 1, 0x0c, 3, 0x23, 0, 0xf7], None),
    ]);
    steps
}

#[test]
fn podxt_current_tone_publishes_only_after_a_full_reply_and_checked_release() {
    for (reply, release_fails, expected) in [
        (Some(tone_reply()), None, State::Verified),
        (
            Some(vec![0xf0, 0, 1, 0x0c, 3, 0x74, 0x0a, 0xf7]),
            None,
            State::Incomplete,
        ),
        (
            Some(tone_reply()),
            Some(ProductProfile::PodxtLive),
            State::CleanupFailed,
        ),
    ] {
        let mut backend = CaptureBackend::new(vec![pod(vec![
            pod_identity(),
            (podxt::PodxtRequest::EditBuffer.bytes(), reply),
        ])]);
        backend.state.release_fails = release_fails;
        let report = run_command(W::DeviceReadCurrent, &["podxt", "--yes"], &backend, fixture);
        backend.assert_finished(1);
        assert_eq!(report.units[0].state, expected, "{report:?}");
        if expected == State::Verified {
            let rendered = report.render(true).unwrap();
            let json: serde_json::Value = serde_json::from_str(&rendered).unwrap();
            assert_eq!(json["units"][0]["tone"]["name"], "Stage");
            assert_eq!(
                json["units"][0]["tone"]["controller_values"]
                    .as_array()
                    .unwrap()
                    .len(),
                128
            );
        } else {
            assert!(report.units[0].tone.is_none());
        }
    }
}

#[test]
fn refusal_does_not_scan_without_consent_or_read_after_an_identity_mismatch() {
    let root = tempfile::tempdir().unwrap();
    let base = root.path().join("new");
    let backend = CaptureBackend::default();
    let report = run_command(
        W::DeviceBackup,
        &["podxt", "--output", base.to_str().unwrap()],
        &backend,
        || panic!("scanned without backup consent"),
    );
    assert_eq!(report.error.as_deref(), Some(CONSENT));
    assert!(!base.exists());
    let (request, reply) = pod_identity();
    let mut wrong = reply.unwrap();
    wrong[15] = 2;
    for command in [W::DeviceReadCurrent, W::DeviceBackup] {
        let backend = CaptureBackend::new(vec![pod(vec![(request.clone(), Some(wrong.clone()))])]);
        let mut args = vec!["podxt", "--yes"];
        if command == W::DeviceBackup {
            args.extend(["--output", base.to_str().unwrap()]);
        }
        let report = run_command(command, &args, &backend, fixture);
        backend.assert_finished(1);
        assert_eq!(report.units[0].state, State::Unverified, "{report:?}");
    }
    let (request, reply) = variax_identity();
    let mut wrong = reply.unwrap();
    wrong[15] = b'1';
    let backend = CaptureBackend::new(vec![
        pod(vec![pod_identity()]),
        guitar(vec![(request, Some(wrong))]),
    ]);
    let report = backup("variax", &root.path().join("wrong-guitar"), &backend);
    backend.assert_finished(2);
    assert_eq!(report.units[0].state, State::Unverified, "{report:?}");
}

#[cfg(feature = "usb")]
#[test]
fn electric_500_700_identity_is_shared_and_does_not_admit_current_settings() {
    use crate::linux_transport::SYNTHETIC_MEMBER_ZERO_IDENTITY;

    for (member, expected_model) in [
        (0, "Variax 500/700"),
        (1, "Variax (unknown member)"),
        // #620: members 2 and 6 are the Variax Bass and Bass 705. They are
        // named now; the read stays refused, as before.
        (2, "Variax Bass"),
        (5, "Variax (unknown member)"),
        (6, "Variax Bass 705"),
    ] {
        let mut reply = SYNTHETIC_MEMBER_ZERO_IDENTITY;
        reply[10] = member;
        let backend = CaptureBackend::new(vec![
            pod(vec![pod_identity()]),
            guitar(vec![(
                VariaxRequest::Identity.bytes(),
                Some(reply.to_vec()),
            )]),
        ]);
        let report = run_command(
            W::DeviceReadCurrent,
            &["variax", "--yes"],
            &backend,
            fixture,
        );
        backend.assert_finished(2);
        let row = &report.units[0];
        assert_eq!(row.model, expected_model);
        assert_eq!(row.state, State::Unverified, "{report:?}");
        assert!(row.settings.is_none());
        assert!(row.operations.is_empty());
    }
}

#[cfg(feature = "usb")]
#[test]
fn variax_current_read_rechecks_identity_and_withholds_failed_snapshots() {
    use VariaxRequest::{Identity, SessionOff, SessionOn};

    let mut missing_second_block = metadata_pair(b"Rig");
    missing_second_block[1].1 = None;
    let read = |metadata| {
        [variax_identity(), (SessionOn.bytes(), None)]
            .into_iter()
            .chain(metadata)
            .chain([(SessionOff.bytes(), None)])
            .collect()
    };
    for (requests, release_fails, expected, detail_prefix) in [
        (
            vec![(Identity.bytes(), pod_identity().1)],
            false,
            State::Incomplete,
            "The reply is not a Variax identity.",
        ),
        (
            vec![(
                Identity.bytes(),
                Some(crate::linux_transport::SYNTHETIC_MEMBER_ZERO_IDENTITY.to_vec()),
            )],
            false,
            State::Unverified,
            "The connected device",
        ),
        (
            read(missing_second_block),
            false,
            State::Incomplete,
            "No 200-byte metadata reply to Metadata2.",
        ),
        (
            read(metadata_pair(b"Rig")),
            true,
            State::CleanupFailed,
            "Checked release failed: Fake release failed.",
        ),
    ] {
        let mut backend = CaptureBackend::new(vec![
            pod(vec![pod_identity()]),
            guitar(vec![variax_identity()]),
            guitar(requests),
        ]);
        backend.fail_release_on_close = release_fails.then_some(3);
        let report = run_command(
            W::DeviceReadCurrent,
            &["variax", "--yes"],
            &backend,
            fixture,
        );
        backend.assert_finished(3);
        let row = &report.units[0];
        assert_eq!(row.state, expected, "{report:?}");
        let detail = row.detail.as_deref().unwrap();
        assert!(detail.starts_with(detail_prefix), "{report:?}");
        if release_fails {
            assert_eq!(detail, detail_prefix);
        }
        assert!(row.settings.is_none());
        assert!(row.operations.is_empty());
    }
}

#[test]
fn usb_unit_selection_precedes_open_and_pins_the_selected_location() {
    let inventory = || {
        let mut units = fixture();
        units.push(Bridge {
            standalone_variax: false,
            id: "8-3".into(),
            detail: None,
            location: Some(Location {
                standalone_variax: false,
                path: "8-3".into(),
                address: 8,
            }),
        });
        units
    };
    let backend = CaptureBackend::default();
    let report = run_command(
        W::DeviceReadCurrent,
        &["podxt", "--yes"],
        &backend,
        inventory,
    );
    assert!(report.error.unwrap().contains("--unit"));
    let backend = CaptureBackend::new(vec![pod(vec![pod_identity(), tone()])]);
    let report = run_command(
        W::DeviceReadCurrent,
        &["podxt", "--unit", "podxt:8-3", "--yes"],
        &backend,
        inventory,
    );
    backend.assert_finished(1);
    assert!(report.error.is_none(), "{report:?}");
    assert_eq!(backend.state.opened.borrow()[0].0, "8-3");
}

#[test]
fn complete_podxt_backup_has_all_299_entries_and_a_verified_manifest() {
    let root = tempfile::tempdir().unwrap();
    let mut steps = pod_start();
    for entry in podxt::Location::all(&podxt::BankKind::ALL) {
        steps.push((
            podxt::PodxtRequest::Stored(entry).bytes(),
            Some(tone_reply()),
        ));
    }
    steps.push(tone());
    let backend = CaptureBackend::new(vec![pod(steps)]);
    let report = backup("podxt", root.path(), &backend);
    backend.assert_finished(1);
    assert!(report.error.is_none(), "{report:?}");
    let capture = report.units[0].backup.as_ref().unwrap();
    assert!(capture.complete);
    assert_eq!(capture.captured_entries, 299);
    let progress = backend.progress.borrow();
    assert!(
        progress
            .iter()
            .any(|line| line.starts_with("PODxt Live 1 of 299."))
    );
    assert!(
        progress
            .last()
            .unwrap()
            .starts_with("PODxt Live 299 of 299.")
    );
    let output = report.render(false).unwrap();
    assert!(output.contains("Backup succeeded. Entries captured: 299."));
    assert!(output.contains(capture.path.to_str().unwrap()));
    assert!(verified_manifest_entries(&capture.path).unwrap().len() > 299);
}

#[test]
fn incomplete_and_cancelled_podxt_backups_keep_partial_entries() {
    let first = podxt::Location::new(podxt::BankKind::Tones, 0).unwrap();
    let second = podxt::Location::new(podxt::BankKind::Tones, 1).unwrap();
    let first = podxt::PodxtRequest::Stored(first).bytes();
    for cancelled in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let mut steps = pod_start();
        steps.push((first.clone(), Some(tone_reply())));
        let second = podxt::PodxtRequest::Stored(second).bytes();
        steps.push((second.clone(), None));
        if !cancelled {
            steps.push(tone());
        }
        let mut backend = CaptureBackend::new(vec![pod(steps)]);
        backend.state.cancel_on = cancelled.then_some(second);
        let report = backup("podxt", root.path(), &backend);
        backend.assert_finished(1);
        assert_eq!(
            report.units[0].state,
            if cancelled {
                State::Cancelled
            } else {
                State::Incomplete
            },
            "{report:?}"
        );
        assert!(report.error.is_some());
        assert!(report.render(false).unwrap().contains("Partial backup"));
        let capture = report.units[0].backup.as_ref().unwrap();
        assert!(!capture.complete);
        assert_eq!(capture.captured_entries, 1);
        assert!(
            backend
                .progress
                .borrow()
                .iter()
                .any(|line| line.starts_with("PODxt Live 1 of 299."))
        );
        assert!(
            report
                .render(false)
                .unwrap()
                .contains("Backup failed. Partial backup saved. Entries captured: 1.")
        );
        assert!(capture.path.to_str().unwrap().ends_with("-INCOMPLETE"));
        assert!(verified_manifest_entries(&capture.path).is_ok());
    }
}

#[test]
fn device_check_variax_backup_matches_linux_and_macos_capture_files() {
    use crate::{
        library_backup,
        variax_library::{BackupResult, BackupSource},
    };

    let linux = tempfile::tempdir().unwrap();
    let mac = tempfile::tempdir().unwrap();
    let capture = |route, root: &FilePath, release: Result<(), String>| {
        let fake = Fake::default();
        let mut script = Some(guitar_sweep(false));
        let finished = Cell::new(false);
        let result = library_backup::backup_variax_with(
            root,
            |_| {
                Ok((
                    Script {
                        fake: &fake,
                        path: Path::VariaxViaPodxt,
                        route,
                        steps: script.take().expect("one open on a complete sweep").into(),
                        queued: None,
                        elapsed: Duration::ZERO,
                    },
                    Some("8-2.1".into()),
                ))
            },
            |link| {
                assert!(link.steps.is_empty(), "missing requests: {:?}", link.steps);
                assert!(link.queued.is_none());
                assert!(!finished.replace(true));
                release.clone()
            },
            |_| {},
            |_| {},
        );
        assert!(finished.get());
        result
    };
    let [linux_backup, mac_backup] = [
        (RouteClass::LinuxVariaxViaPodxtUsb, linux.path()),
        (RouteClass::MacVariaxViaPodxtUsb, mac.path()),
    ]
    .map(|(route, root)| {
        let BackupResult::Variax { backup, notice } = capture(route, root, Ok(())).unwrap() else {
            panic!("expected a verified Variax backup");
        };
        assert_eq!(backup.source, BackupSource::DeviceCheck);
        assert!(notice.contains("Presets read: 60 of 60. Bank names read: 12 of 12."));
        assert!(notice.contains("A read afterwards matched the original."));
        backup
    });
    assert_eq!(linux_backup.identity, mac_backup.identity);
    let entries = linux_backup.verified_entries().unwrap();
    assert_eq!(entries, mac_backup.verified_entries().unwrap());
    assert_eq!(
        entries
            .iter()
            .filter(|name| name.starts_with("presets/"))
            .count(),
        120
    );
    assert_eq!(
        entries
            .iter()
            .filter(|name| name.starts_with("bank-names/"))
            .count(),
        12
    );
    for name in entries.iter().filter(|name| name.as_str() != "log.txt") {
        assert_eq!(
            std::fs::read(linux_backup.folder().join(name)).unwrap(),
            std::fs::read(mac_backup.folder().join(name)).unwrap(),
            "{name}"
        );
    }

    let failed = tempfile::tempdir().unwrap();
    let error = capture(
        RouteClass::MacVariaxViaPodxtUsb,
        failed.path(),
        Err("simulated release failure".into()),
    )
    .unwrap_err();
    assert!(error.contains("The guitar interface was not released: simulated release failure"));
    let folder = std::fs::read_dir(failed.path())
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    assert!(folder.to_string_lossy().ends_with("-INCOMPLETE"));
    assert_eq!(entries, verified_manifest_entries(&folder).unwrap());
}

#[test]
fn variax_silence_retries_on_the_same_handle_then_reopens_after_release() {
    let root = tempfile::tempdir().unwrap();
    let no_answer = (VariaxRequest::Identity.bytes(), None);
    let backend = CaptureBackend::new(vec![
        pod(vec![pod_identity()]),
        guitar(vec![no_answer.clone(), no_answer]),
        guitar(guitar_sweep(false)),
    ]);
    let report = backup("variax", root.path(), &backend);
    backend.assert_finished(3);
    assert_eq!(backend.reopened.get(), 1);
    assert!(report.error.is_none(), "{report:?}");
    let capture = report.units[0].backup.as_ref().unwrap();
    assert!(capture.complete);
    assert_eq!(capture.captured_entries, 60);
    let progress = backend.progress.borrow();
    assert!(
        progress
            .iter()
            .any(|line| line.starts_with("Variax 1 of 60."))
    );
    assert!(progress.last().unwrap().starts_with("Variax 60 of 60."));
    let output = report.render(false).unwrap();
    assert!(output.contains("Backup succeeded. Entries captured: 60."));
    assert!(output.contains(capture.path.to_str().unwrap()));
    assert!(
        report.units[0]
            .detail
            .as_deref()
            .unwrap()
            .contains("A read afterwards matched the original.")
    );
    assert!(verified_manifest_entries(&capture.path).is_ok());
}

#[test]
fn variax_cancellation_reselects_the_original_then_preserves_the_partial_capture() {
    let root = tempfile::tempdir().unwrap();
    let mut backend =
        CaptureBackend::new(vec![pod(vec![pod_identity()]), guitar(guitar_sweep(true))]);
    backend.state.cancel_on =
        Some(VariaxRequest::Program(variax::Preset::new(0, 0).unwrap()).bytes());
    let report = backup("variax", root.path(), &backend);
    backend.assert_finished(2);
    assert_eq!(report.units[0].state, State::Cancelled, "{report:?}");
    let capture = report.units[0].backup.as_ref().unwrap();
    assert!(!capture.complete);
    assert_eq!(capture.captured_entries, 1);
    assert!(
        report.units[0]
            .detail
            .as_deref()
            .unwrap()
            .contains("A read afterwards matched the original.")
    );
}

#[test]
fn locked_backup_gate_stops_before_inventory_or_link_open() {
    let seen = RefCell::new(Vec::new());
    let result = admitted_checked(
        &Action::Backup,
        |gate| {
            seen.borrow_mut().push(gate);
            if gate == Gate::DeviceCheckBackup {
                Err("Device Check backup gate is locked.".into())
            } else {
                Ok(())
            }
        },
        || panic!("entered device workflow behind a locked backup gate"),
    );
    assert!(result.unwrap_err().contains("backup gate is locked"));
    assert_eq!(
        *seen.borrow(),
        [
            Gate::OsDiscovery,
            Gate::IdentityRequest,
            Gate::DeviceCheckCurrentSettingsRead,
            Gate::DeviceCheckBackup
        ]
    );
}

#[test]
fn backup_log_records_a_typed_outcome_without_tone_path_or_unit_values() {
    use crate::session_log::{SessionLog, Severity};

    let output = tempfile::tempdir().unwrap();
    let log_folder = tempfile::tempdir().unwrap();
    let (log, guard) =
        SessionLog::open_lossless_for_test(Some(log_folder.path().into()), Severity::Trace);
    let trace = Trace::with_log(&log, Endpoint::Workbench);
    let root = output.path().join("private-output-root");
    let first = podxt::Location::new(podxt::BankKind::Tones, 0).unwrap();
    let mut steps = pod_start();
    steps.push((podxt::PodxtRequest::Stored(first).bytes(), None));
    steps.push(tone());
    let backend = CaptureBackend::new(vec![pod(steps)]);
    let request = parse(
        W::DeviceBackup,
        &[
            "podxt".into(),
            "--yes".into(),
            "--output".into(),
            root.into_os_string(),
        ],
    )
    .unwrap();
    let report = run(&request, &trace, || Ok(fixture()), &backend);
    assert_eq!(report.units[0].state, State::Incomplete);
    backend.assert_finished(1);
    drop(guard);
    let logged = std::fs::read_to_string(log.status().path.unwrap()).unwrap();
    for private in ["8-2.1", "private-output-root", "Stage"] {
        assert!(!logged.contains(private), "session log leaked {private}");
    }
    let rows: Vec<serde_json::Value> = logged
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    for phase in ["consent", "worker_started", "worker_completed"] {
        assert!(
            rows.iter().any(|row| {
                row["category"] == "device_check_aux"
                    && row["action"] == "podxt_backup"
                    && row["phase"] == phase
            }),
            "missing backup phase {phase}"
        );
    }
    assert!(
        rows.iter()
            .any(|row| row["category"] == "checked_release" && row["success"] == true)
    );
}

#[test]
fn full_variax_backup_keeps_verified_program_bytes_when_a_later_checksum_fails() {
    use variax::span_read::{BUFFER_WORDS, PresetSpan};

    let root = tempfile::tempdir().unwrap();
    let original = variax::Preset::new(0, 0).unwrap();
    let next = variax::Preset::new(0, 1).unwrap();
    let mut sweep = vec![
        variax_identity(),
        (vec![0xf0, 0, 1, 0x0c, 3, 0x23, 1, 0xf7], None),
        (VariaxRequest::SessionOn.bytes(), None),
    ];
    sweep.extend(metadata_pair(b"004"));
    for (preset, tag, corrupt) in [(original, b"004", false), (next, b"003", true)] {
        sweep.push((VariaxRequest::Program(preset).bytes(), None));
        sweep.extend(metadata_pair(tag));
        for start in (0..BUFFER_WORDS).step_by(32) {
            let count = (BUFFER_WORDS - start).min(32);
            let span = PresetSpan::new(start, count).unwrap();
            let mut reply = vec![0xf0, 0, 1, 0x0c, 7, 4, 0x3c];
            for index in start..start + count {
                let value = u32::from(corrupt && index == BUFFER_WORDS - 1);
                reply.extend(crate::encode_word(value).unwrap());
            }
            reply.push(0xf7);
            sweep.push((span.bytes(), Some(reply)));
        }
    }
    sweep.push((VariaxRequest::Program(original).bytes(), None));
    sweep.extend(metadata_pair(b"004"));
    sweep.extend([
        (VariaxRequest::SessionOff.bytes(), None),
        (vec![0xf0, 0, 1, 0x0c, 3, 0x23, 0, 0xf7], None),
    ]);

    let backend = CaptureBackend::new(vec![
        pod(vec![pod_identity()]),
        guitar(vec![variax_identity()]),
        guitar(sweep),
    ]);
    let report = run_command(
        W::DeviceBackup,
        &[
            "variax",
            "--full",
            "--yes",
            "--output",
            root.path().to_str().unwrap(),
        ],
        &backend,
        fixture,
    );
    backend.assert_finished(3);
    assert!(report.error.is_some());
    let row = &report.units[0];
    assert_eq!(row.state, State::Incomplete);
    assert!(
        row.detail
            .as_ref()
            .unwrap()
            .contains("Firmware checksum mismatch")
    );
    assert!(
        row.detail
            .as_ref()
            .unwrap()
            .contains("A read afterwards matched the original.")
    );
    let capture = row.backup.as_ref().unwrap();
    assert!(!capture.complete);
    assert_eq!(capture.captured_entries, 1);
    let name = capture.path.file_name().unwrap().to_str().unwrap();
    assert!(name.starts_with("variax-full-library-") && name.ends_with("-INCOMPLETE"));
    let program = "programs/04-Custom_1-1.bin";
    assert_eq!(
        std::fs::read(capture.path.join(program)).unwrap(),
        vec![0; 3276]
    );
    assert!(
        verified_manifest_entries(&capture.path)
            .unwrap()
            .contains(&program.to_owned())
    );
    assert!(!capture.path.join("programs/03-Custom_1-2.bin").exists());
    assert!(report.render(false).unwrap().contains("Partial backup"));
}

#[test]
fn full_variax_backup_requires_its_settings_gate_and_a_supported_family() {
    let result = admitted_checked(
        &Action::FullBackup,
        |gate| {
            if gate == Gate::CurrentSettingsRead {
                Err("The current-settings gate is locked.".into())
            } else {
                Ok(())
            }
        },
        || panic!("opened a link behind the current-settings gate"),
    );
    assert!(result.unwrap_err().contains("current-settings gate"));
    assert!(
        parse(
            W::DeviceBackup,
            &["podxt", "--full", "--output", "capture"].map(OsString::from),
        )
        .is_err()
    );
}

mod downloads;

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn cli_offers_once_a_family_verifies_and_only_remembers_an_explicit_choice() {
    use crate::cli_device::startup_backup;
    use crate::session_log::{SessionLog, Severity};

    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let (log, guard) = SessionLog::open_lossless_for_test(Some(root.join("logs")), Severity::Trace);
    let trace = Trace::with_log(&log, Endpoint::Workbench);
    let backend = CaptureBackend::new(vec![pod(vec![pod_identity()]); 3]);
    let request = |flags: &[&str]| {
        let args: Vec<_> = ["podxt", "--json", "--yes"]
            .into_iter()
            .chain(flags.iter().copied())
            .map(OsString::from)
            .collect();
        parse(W::DeviceStatus, &args).unwrap()
    };

    let mut hint = Vec::new();
    let report = startup_backup::run(
        &request(&[]),
        &trace,
        || Ok(fixture()),
        &backend,
        Some(root),
        |unit| startup_backup::prompt(unit, None::<&mut &[u8]>, &mut hint, || false),
    )
    .unwrap();
    assert!(report.error.is_none());
    assert!(
        String::from_utf8(hint)
            .unwrap()
            .contains("--skip-startup-backup")
    );
    assert!(!crate::startup_backup_decided(root, "podxt"));
    assert!(serde_json::from_str::<serde_json::Value>(&report.render(true).unwrap()).is_ok());

    startup_backup::run(
        &request(&["--skip-startup-backup"]),
        &trace,
        || Ok(fixture()),
        &backend,
        Some(root),
        |_| panic!("explicit skip must not read stdin"),
    )
    .unwrap();
    assert!(crate::startup_backup_decided(root, "podxt"));
    assert!(!crate::startup_backup_decided(root, "variax"));

    startup_backup::run(
        &request(&[]),
        &trace,
        || Ok(fixture()),
        &backend,
        Some(root),
        |_| panic!("a later command must stay quiet"),
    )
    .unwrap();
    backend.assert_finished(3);
    drop(guard);
    let rows = std::fs::read_to_string(log.status().path.unwrap()).unwrap();
    assert_eq!(rows.matches(r#""phase":"startup_offer""#).count(), 2);
    assert_eq!(
        rows.matches(r#""phase":"startup_selection","selected":false"#)
            .count(),
        1
    );
    assert_eq!(
        rows.matches(r#""phase":"startup_choice","accepted":false"#)
            .count(),
        1
    );
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn cli_startup_backup_saves_a_verified_receipt_after_checked_identity_and_release() {
    use crate::cli_device::startup_backup;

    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let destination = root.join("backup");
    let prefs = root.join("editor-preferences.txt");
    let mut steps = pod_start();
    steps.extend(podxt::Location::all(&podxt::BankKind::ALL).map(|entry| {
        (
            podxt::PodxtRequest::Stored(entry).bytes(),
            Some(tone_reply()),
        )
    }));
    steps.push(tone());
    let mut backend = CaptureBackend::new(vec![pod(vec![pod_identity()]), pod(steps)]);
    backend.preferences = Some(prefs.clone());
    let args = [
        "podxt",
        "--yes",
        "--json",
        "--startup-backup",
        destination.to_str().unwrap(),
    ]
    .map(OsString::from);
    let scans = Cell::new(0);
    let report = startup_backup::run(
        &parse(W::DeviceStatus, &args).unwrap(),
        &Trace::begin(Endpoint::Workbench),
        || {
            scans.set(scans.get() + 1);
            Ok(fixture())
        },
        &backend,
        Some(root),
        |_| panic!("explicit backup must not read stdin"),
    )
    .unwrap();
    assert_eq!(scans.get(), 1);
    backend.assert_finished(2);
    assert!(report.error.is_none(), "{report:?}");
    assert!(crate::startup_backup_decided(root, "podxt"));
    let capture = report.units[0].backup.as_ref().unwrap();
    assert_eq!(capture.captured_entries, 299);
    let receipt = crate::variax_library::LibraryPreferences::new(&prefs)
        .latest_podxt_library()
        .expect("other entry points can find this verified backup");
    assert_eq!(
        verified_manifest_entries(receipt.folder()).unwrap(),
        verified_manifest_entries(&capture.path).unwrap(),
    );
    assert_eq!(
        std::fs::read(receipt.folder().join("identity.syx")).unwrap(),
        std::fs::read(capture.path.join("identity.syx")).unwrap(),
    );
    assert!(capture.path.starts_with(destination));
    let sources = std::fs::read_dir(root.join("podxt-library-preferences"))
        .unwrap()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name().to_string_lossy().starts_with("source-"))
        .count();
    assert_eq!(sources, 1);
    std::fs::remove_dir_all(&capture.path).unwrap();
    assert!(!crate::startup_backup_decided(root, "podxt"));
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn cli_startup_backup_asks_for_each_verified_family_and_never_before_verification() {
    use crate::cli_device::startup_backup;

    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let trace = Trace::begin(Endpoint::Workbench);
    let offline = CaptureBackend::default();
    startup_backup::run(
        &parse(W::DeviceStatus, &[]).unwrap(),
        &trace,
        || panic!("no consent must refuse before discovery"),
        &offline,
        Some(root),
        |_| panic!("no verified units"),
    )
    .unwrap();
    let backend = CaptureBackend::new(vec![
        pod(vec![pod_identity()]),
        guitar(vec![(
            VariaxRequest::Identity.bytes(),
            Some(crate::identity_stage::guitar_reply()),
        )]),
    ]);
    let args = ["--yes"].map(OsString::from);
    let mut asked = Vec::new();
    let report = startup_backup::run(
        &parse(W::DeviceStatus, &args).unwrap(),
        &trace,
        || Ok(fixture()),
        &backend,
        Some(root),
        |unit| {
            asked.push(unit.family);
            startup_backup::prompt(unit, Some(&mut &b"n\n"[..]), &mut Vec::new(), || false)
        },
    )
    .unwrap();
    assert!(report.error.is_none(), "{report:?}");
    backend.assert_finished(2);
    assert_eq!(asked, ["podxt", "variax"]);
    assert!(crate::startup_backup_decided(root, "variax"));
    assert!(crate::startup_backup_decided(root, "podxt"));
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn tuner_resolves_skip_or_defer_on_its_only_verified_link() {
    use crate::cli_device::{startup_backup, workflow::stream::Event};
    use podxt::{Global, PodxtRequest};

    let request = parse(
        W::DeviceTuner,
        &["podxt", "--yes", "--json"].map(OsString::from),
    )
    .unwrap();
    let root = tempfile::tempdir().unwrap();
    let stream = vec![
        pod_identity(),
        (PodxtRequest::TunerMode(true).bytes(), None),
        (
            PodxtRequest::QueryGlobal(Global::TunerNote).bytes(),
            Some(vec![0xb0, 69, 0]),
        ),
    ];
    let mut failed = CaptureBackend::new(vec![pod(vec![pod_identity()])]);
    failed.state.release_fails = Some(ProductProfile::PodxtLive);
    assert!(
        startup_backup::run_stream(
            &request,
            &Trace::begin(Endpoint::Workbench),
            || Ok(fixture()),
            &failed,
            Some(root.path()),
            |_| Ok(Some(startup_backup::Choice::Backup(None))),
            |_, event| {
                assert!(matches!(
                    event,
                    Event::Error {
                        state: State::CleanupFailed,
                        ..
                    }
                ));
                Ok(())
            },
        )
        .is_err()
    );
    failed.assert_finished(1);
    assert!(!crate::startup_backup_decided(root.path(), "podxt"));

    let backend = CaptureBackend::new(vec![pod(stream.clone()), pod(stream.clone()), pod(stream)]);
    let mut events = Vec::new();
    for index in 0..3 {
        startup_backup::run_stream(
            &request,
            &Trace::begin(Endpoint::Workbench),
            || Ok(fixture()),
            &backend,
            Some(root.path()),
            |unit| {
                assert!(index < 2);
                assert_eq!(unit.id, "podxt:8-2.1");
                assert_eq!(backend.state.closed.get(), index);
                Ok((index == 1).then_some(startup_backup::Choice::Skip))
            },
            |unit, event| {
                assert_eq!(unit, "podxt:8-2.1");
                assert_eq!(
                    crate::startup_backup_decided(root.path(), "podxt"),
                    index > 0
                );
                events.push(event);
                Ok(())
            },
        )
        .unwrap();
    }
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(
                event,
                Event::Ended {
                    outcome: "completed"
                }
            ))
            .count(),
        3
    );
    backend.assert_finished(3);
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn tuner_starts_accepted_backup_after_release_and_resumes_the_original_attachment() {
    use crate::cli_device::{startup_backup, workflow::stream::Event};
    use podxt::{Global, PodxtRequest};

    let root = tempfile::tempdir().unwrap();
    let destination = root.path().join("custom");
    let request = parse(
        W::DeviceTuner,
        &[
            "podxt",
            "--yes",
            "--startup-backup",
            destination.to_str().unwrap(),
        ]
        .map(OsString::from),
    )
    .unwrap();
    let mut backup = pod_start();
    backup.extend(
        podxt::Location::all(&podxt::BankKind::ALL)
            .map(|entry| (PodxtRequest::Stored(entry).bytes(), Some(tone_reply()))),
    );
    backup.push(tone());
    let mut backend = CaptureBackend::new(vec![
        pod(vec![pod_identity()]),
        pod(backup),
        pod(vec![
            pod_identity(),
            (PodxtRequest::TunerMode(true).bytes(), None),
            (
                PodxtRequest::QueryGlobal(Global::TunerNote).bytes(),
                Some(vec![0xb0, 69, 0]),
            ),
        ]),
    ]);
    backend.preferences = Some(root.path().join("editor-preferences.txt"));
    let scans = Cell::new(0);
    let mut events = Vec::new();
    startup_backup::run_stream(
        &request,
        &Trace::begin(Endpoint::Workbench),
        || {
            scans.set(scans.get() + 1);
            Ok(fixture())
        },
        &backend,
        Some(root.path()),
        |_| panic!("the script already chose its backup folder"),
        |_, event| {
            if let Event::Backup { ref path, .. } = event {
                assert!(path.starts_with(&destination));
                assert_eq!(backend.state.closed.get(), 2);
                assert!(crate::startup_backup_decided(root.path(), "podxt"));
            }
            events.push(event);
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(scans.get(), 1);
    assert!(matches!(
        events.as_slice(),
        [
            Event::Backup {
                complete: true,
                captured_entries: 299,
                ..
            },
            Event::TunerMode { active: false },
            Event::Ended {
                outcome: "completed"
            },
        ]
    ));
    backend.assert_finished(3);
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn unverified_status_leaves_an_explicit_startup_skip_unrecorded() {
    use crate::{
        cli_device::startup_backup,
        session_log::{SessionLog, Severity},
    };

    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let (log, guard) = SessionLog::open_lossless_for_test(Some(root.join("logs")), Severity::Trace);
    let trace = Trace::with_log(&log, Endpoint::Workbench);
    let request = parse(
        W::DeviceStatus,
        &["podxt", "--yes", "--skip-startup-backup"].map(OsString::from),
    )
    .unwrap();
    let backend = Fake {
        unverified_pod: true,
        ..Fake::default()
    };
    let report = startup_backup::run(
        &request,
        &trace,
        || Ok(fixture()),
        &backend,
        Some(root),
        |_| panic!("unsupported firmware may not prompt"),
    )
    .unwrap();
    assert_eq!(report.units[0].state, State::Unverified);
    assert_eq!(backend.closed.get(), 1);
    assert!(!crate::startup_backup_decided(root, "podxt"));
    drop(guard);
    let rows = std::fs::read_to_string(log.status().path.unwrap()).unwrap();
    assert!(!rows.contains(r#""phase":"startup_offer""#));
    assert!(!rows.contains(r#""phase":"startup_choice""#));
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn podxt_one_shot_commands_require_consent_and_complete_accepted_backups() {
    use super::{
        podxt_review::snapshot,
        recall::{Scenario, channel, step, tone as review_tone},
    };
    use crate::cli_device::startup_backup;
    use podxt::PodxtRequest;

    let input = tempfile::tempdir().unwrap();
    let backup = super::store::backup(input.path());
    let backup_path = backup.to_str().unwrap();
    let target = channel("1B");
    let current = || snapshot(review_tone(b"Playing", 10));
    let mut locker = current();
    locker.push(step(
        PodxtRequest::Stored(target),
        review_tone(b"Stored", 20),
    ));
    for (command, positionals, action, expected) in [
        (
            W::DeviceSelectPodxt,
            &["1B"][..],
            vec![
                pod_identity(),
                (PodxtRequest::Program(target).bytes(), None),
            ],
            State::Sent,
        ),
        (
            W::DeviceRecall,
            &["podxt", "1B"],
            Scenario::Clean.steps(crate::identity_stage::bridge_reply()),
            State::Verified,
        ),
        (
            W::DeviceReviewLockerChannel,
            &["podxt", "1B"],
            locker,
            State::Verified,
        ),
        (
            W::DeviceReviewCurrentStore,
            &["podxt"],
            current(),
            State::Verified,
        ),
        (
            W::DeviceVerifyCurrentStoreBackup,
            &["podxt", backup_path],
            current(),
            State::Verified,
        ),
        (
            W::DeviceVerifyWholeToneBackup,
            &["podxt", backup_path],
            current(),
            State::Verified,
        ),
    ] {
        let root = tempfile::tempdir().unwrap();
        let trace = Trace::begin(Endpoint::Workbench);
        for consent in ["--yes", "--confirm"] {
            let args: Vec<_> = positionals
                .iter()
                .copied()
                .chain([consent, "--startup-backup"])
                .map(OsString::from)
                .collect();
            let backend = CaptureBackend::default();
            let report = startup_backup::run(
                &parse(command, &args).unwrap(),
                &trace,
                || panic!("discovery before consent for {command:?}"),
                &backend,
                Some(root.path()),
                |_| panic!("startup offer before consent for {command:?}"),
            )
            .unwrap();
            assert!(report.error.is_some(), "{command:?}: {report:?}");
            backend.assert_finished(0);
            assert!(!crate::startup_backup_decided(root.path(), "podxt"));
        }

        let mut sweep = pod_start();
        sweep.extend(
            podxt::Location::all(&podxt::BankKind::ALL)
                .map(|slot| (PodxtRequest::Stored(slot).bytes(), Some(tone_reply()))),
        );
        sweep.push(tone());
        let mut backend = CaptureBackend::new(vec![pod(action), pod(sweep)]);
        backend.preferences = Some(root.path().join("editor-preferences.txt"));
        let output = root.path().join("custom-output");
        let args: Vec<_> = positionals
            .iter()
            .copied()
            .chain(["--yes", "--confirm"])
            .map(OsString::from)
            .collect();
        let report = startup_backup::run(
            &parse(command, &args).unwrap(),
            &trace,
            || Ok(fixture()),
            &backend,
            Some(root.path()),
            |unit| {
                assert_eq!(backend.state.closed.get(), 1, "{command:?}");
                assert_eq!(unit.id, "podxt:8-2.1");
                Ok(Some(startup_backup::Choice::Backup(Some(output.clone()))))
            },
        )
        .unwrap();
        backend.assert_finished(2);
        assert!(report.error.is_none(), "{command:?}: {report:?}");
        let unit = &report.units[0];
        assert_eq!(unit.state, expected);
        let capture = unit.backup.as_ref().unwrap();
        assert!(capture.complete);
        assert_eq!(capture.captured_entries, 299);
        assert!(output.is_dir());
        assert!(crate::startup_backup_decided(root.path(), "podxt"));
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn one_shot_commands_withhold_offer_on_failed_release_and_variax_selection() {
    use crate::cli_device::startup_backup;

    let root = tempfile::tempdir().unwrap();
    let trace = Trace::begin(Endpoint::Workbench);
    let select = |command, args: &[&str], backend: &CaptureBackend| {
        let args: Vec<_> = args.iter().map(OsString::from).collect();
        startup_backup::run(
            &parse(command, &args).unwrap(),
            &trace,
            || Ok(fixture()),
            backend,
            Some(root.path()),
            |_| panic!("unproven backup offered for {command:?}"),
        )
        .unwrap()
    };

    let mut podxt = CaptureBackend::new(vec![pod(vec![
        pod_identity(),
        (
            podxt::PodxtRequest::Program(super::recall::channel("1B")).bytes(),
            None,
        ),
    ])]);
    podxt.state.release_fails = Some(ProductProfile::PodxtLive);
    let report = select(W::DeviceSelectPodxt, &["1B", "--yes", "--confirm"], &podxt);
    assert!(report.error.is_some());
    assert!(
        report.units[0]
            .detail
            .as_deref()
            .unwrap()
            .contains("Fake release failed")
    );
    podxt.assert_finished(1);

    let guitar_slot = variax::Preset::new(0, 2).unwrap();
    let variax = CaptureBackend::new(vec![
        pod(vec![pod_identity()]),
        guitar(vec![
            variax_identity(),
            (VariaxRequest::Program(guitar_slot).bytes(), None),
        ]),
    ]);
    let report = select(
        W::DeviceSelectVariax,
        &["Custom 1", "3", "--yes", "--confirm"],
        &variax,
    );
    assert!(report.error.is_none(), "{report:?}");
    assert_eq!(report.units[0].state, State::Sent);
    variax.assert_finished(2);
    assert!(!crate::startup_backup_decided(root.path(), "podxt"));
    assert!(!crate::startup_backup_decided(root.path(), "variax"));
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn edit_stage_and_stores_offer_only_after_proven_success() {
    use crate::cli_device::startup_backup;

    for (command, positionals, script, expected) in [
        (
            W::DevicePodxtEdit,
            &["podxt", "drive", "64"][..],
            super::podxt_edits::write_script(64),
            State::Verified,
        ),
        (
            W::DevicePodxtStage,
            &["podxt", "drive", "64"],
            super::podxt_edits::snapshot(0),
            State::Staged,
        ),
        (
            W::DeviceStore,
            &["podxt", "17B"],
            super::store::Scenario::Verified.steps(crate::identity_stage::bridge_reply()),
            State::Verified,
        ),
        (
            W::DeviceStoreCurrent,
            &["podxt", "17B"],
            super::podxt_review::current_store_script(super::recall::tone(b"Playing", 10)),
            State::Verified,
        ),
    ] {
        exercise_edit_backup(
            command,
            positionals,
            script,
            |args, case, backend, root, choose| {
                let report = startup_backup::run(
                    &parse(command, args).unwrap(),
                    &Trace::begin(Endpoint::Workbench),
                    || edit_backup_inventory(case),
                    backend,
                    Some(root),
                    choose,
                )
                .unwrap();
                if case.action_succeeds() {
                    assert!(report.error.is_none(), "{command:?}: {report:?}");
                    let unit = &report.units[0];
                    assert_eq!(unit.id, "podxt:8-2.1");
                    assert_eq!(unit.state, expected);
                    if matches!(command, W::DeviceStore | W::DeviceStoreCurrent) {
                        assert_eq!(unit.stored_slot.as_deref(), Some("17B"));
                    } else {
                        let edit = unit.edit.as_ref().unwrap();
                        assert_eq!(edit.observed, (command == W::DevicePodxtEdit).then_some(64));
                    }
                    if case == EditBackupCase::Accept {
                        let capture = unit.backup.as_ref().unwrap();
                        assert!(capture.complete);
                        assert_eq!(capture.captured_entries, 299);
                    } else {
                        assert!(unit.backup.is_none());
                    }
                } else {
                    assert!(report.error.is_some(), "{command:?}: {report:?}");
                    assert!(report.units.iter().all(|unit| unit.backup.is_none()));
                    if case == EditBackupCase::FailedRelease {
                        assert_eq!(report.units[0].state, State::CleanupFailed);
                    }
                }
            },
        );
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn try_tone_offers_only_after_verified_restore_and_release() {
    use crate::cli_device::try_tone;

    exercise_edit_backup(
        W::DeviceTryCurrentTone,
        &[],
        super::try_tone::transcript(),
        |args, case, backend, root, choose| {
            let mut terminal = Vec::new();
            let result = try_tone::run_attached(
                args,
                &Trace::begin(Endpoint::Workbench),
                || edit_backup_inventory(case),
                backend,
                Some(root),
                choose,
                &mut terminal,
            );
            let output = String::from_utf8(terminal).unwrap();
            if case.action_succeeds() {
                assert!(result.is_ok(), "{result:?}");
                assert!(output.contains("accepted and then put back"));
                assert_eq!(
                    output.contains("Backup succeeded. Entries captured: 299."),
                    case == EditBackupCase::Accept,
                );
            } else {
                assert!(result.is_err());
                assert!(output.is_empty());
            }
        },
    );
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EditBackupCase {
    Accept,
    Skip,
    Defer,
    FailedRelease,
    WrongIdentity,
    MissingConsent,
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
impl EditBackupCase {
    fn action_succeeds(self) -> bool {
        matches!(self, Self::Accept | Self::Skip | Self::Defer)
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn edit_backup_inventory(case: EditBackupCase) -> Result<Vec<Bridge>, String> {
    assert_ne!(
        case,
        EditBackupCase::MissingConsent,
        "discovery before consent"
    );
    let mut bridges = fixture();
    let mut decoy = bridges[0].clone();
    decoy.id = "8-3".into();
    decoy.location.as_mut().unwrap().path = "8-3".into();
    bridges.insert(0, decoy);
    Ok(bridges)
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn exercise_edit_backup(
    command: W,
    positionals: &[&str],
    script: Vec<Step>,
    execute: impl Fn(
        &[OsString],
        EditBackupCase,
        &CaptureBackend,
        &FilePath,
        &mut dyn FnMut(
            &UnitReport,
        ) -> Result<
            Option<crate::cli_device::startup_backup::Choice>,
            crate::cli_output::CommandError,
        >,
    ),
) {
    for case in [
        EditBackupCase::Accept,
        EditBackupCase::Skip,
        EditBackupCase::Defer,
        EditBackupCase::FailedRelease,
        EditBackupCase::WrongIdentity,
        EditBackupCase::MissingConsent,
    ] {
        let root = tempfile::tempdir().unwrap();
        let output = root.path().join("backup");
        let mut args: Vec<_> = positionals
            .iter()
            .copied()
            .chain(["--yes", "--unit", "podxt:8-2.1"])
            .map(OsString::from)
            .collect();
        if case != EditBackupCase::MissingConsent {
            args.push("--confirm".into());
        }
        match case {
            EditBackupCase::Skip => args.push("--skip-startup-backup".into()),
            EditBackupCase::Defer => {}
            _ => args.extend(["--startup-backup".into(), output.as_os_str().into()]),
        }

        let links = match case {
            EditBackupCase::Accept => {
                let mut sweep = pod_start();
                sweep.extend(podxt::Location::all(&podxt::BankKind::ALL).map(|slot| {
                    (
                        podxt::PodxtRequest::Stored(slot).bytes(),
                        Some(tone_reply()),
                    )
                }));
                sweep.push(tone());
                vec![pod(script.clone()), pod(sweep)]
            }
            EditBackupCase::WrongIdentity => {
                let mut wrong = pod_identity();
                wrong.1.as_mut().unwrap()[15] = 2;
                vec![pod(vec![wrong])]
            }
            EditBackupCase::MissingConsent => vec![],
            _ => vec![pod(script.clone())],
        };
        let releases = links.len();
        let mut backend = CaptureBackend::new(links);
        backend.preferences = Some(root.path().join("editor-preferences.txt"));
        if case == EditBackupCase::FailedRelease {
            backend.state.release_fails = Some(ProductProfile::PodxtLive);
        }
        let mut prompts = 0;
        execute(&args, case, &backend, root.path(), &mut |unit| {
            assert_eq!(case, EditBackupCase::Defer, "{command:?}");
            assert_eq!(backend.state.closed.get(), 1);
            assert_eq!(unit.id, "podxt:8-2.1");
            prompts += 1;
            Ok(None)
        });
        assert_eq!(prompts, usize::from(case == EditBackupCase::Defer));
        backend.assert_finished(releases);
        assert!(
            backend.state.opened.borrow().iter().all(|(path, profile)| {
                path == "8-2.1" && *profile == ProductProfile::PodxtLive
            }),
            "{command:?} {case:?}"
        );
        assert_eq!(output.exists(), case == EditBackupCase::Accept);
        assert_eq!(
            crate::startup_backup_decided(root.path(), "podxt"),
            matches!(case, EditBackupCase::Accept | EditBackupCase::Skip),
        );
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn explicit_selection_backup_preserves_the_sent_result_and_exact_attachment() {
    use crate::cli_device::startup_backup;

    for blocked in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let destination = root.path().join("backup");
        let target = super::recall::channel("1B");
        let mut scripts = vec![pod(vec![
            pod_identity(),
            (podxt::PodxtRequest::Program(target).bytes(), None),
        ])];
        if blocked {
            std::fs::write(&destination, b"existing file").unwrap();
        } else {
            let mut backup = pod_start();
            backup.extend(podxt::Location::all(&podxt::BankKind::ALL).map(|slot| {
                (
                    podxt::PodxtRequest::Stored(slot).bytes(),
                    Some(tone_reply()),
                )
            }));
            backup.push(tone());
            scripts.push(pod(backup));
        }
        let mut backend = CaptureBackend::new(scripts);
        backend.preferences = Some(root.path().join("editor-preferences.txt"));
        let args = [
            "1B",
            "--yes",
            "--confirm",
            "--unit",
            "podxt:8-2.1",
            "--startup-backup",
            destination.to_str().unwrap(),
        ]
        .map(OsString::from);
        let scans = Cell::new(0);
        let report = startup_backup::run(
            &parse(W::DeviceSelectPodxt, &args).unwrap(),
            &Trace::begin(Endpoint::Workbench),
            || {
                scans.set(scans.get() + 1);
                let mut bridges = fixture();
                let mut decoy = bridges[0].clone();
                decoy.id = "8-3".into();
                decoy.location.as_mut().unwrap().path = "8-3".into();
                bridges.insert(0, decoy);
                Ok(bridges)
            },
            &backend,
            Some(root.path()),
            |_| panic!("an explicit startup backup must not prompt"),
        )
        .unwrap();
        backend.assert_finished(if blocked { 1 } else { 2 });
        assert_eq!(scans.get(), 1);
        assert!(
            backend
                .state
                .opened
                .borrow()
                .iter()
                .all(|(path, _)| path == "8-2.1")
        );
        let unit = &report.units[0];
        assert_eq!(unit.state, State::Sent);
        assert!(
            unit.detail
                .as_deref()
                .unwrap()
                .starts_with("Program Change sent for 1B.")
        );
        assert_eq!(report.error.is_some(), blocked);
        if blocked {
            assert_eq!(report.status(), report.error.as_ref().unwrap().status);
            assert_eq!(std::fs::read(&destination).unwrap(), b"existing file");
        } else {
            assert!(unit.backup.as_ref().unwrap().complete);
        }
        assert_eq!(
            crate::startup_backup_decided(root.path(), "podxt"),
            !blocked
        );
    }
}

fn locker_read_steps() -> Vec<Step> {
    let mut reply = tone_reply();
    reply.extend([0xf0, 0, 1, 0x0c, 3, 0x72, 0xf7]);
    let slot = |name| podxt::PodxtRequest::Stored(super::recall::channel(name)).bytes();
    vec![
        pod_identity(),
        (slot("2B"), Some(reply.clone())),
        (slot("1A"), Some(reply)),
    ]
}

#[test]
fn locker_startup_backup_follows_the_checked_direct_read() {
    use crate::{
        cli_device::{
            DownloadTerminal,
            locker::{Locker, ReadSlots},
        },
        session_log::{SessionLog, Severity},
    };
    use std::io::Cursor;

    for decision in ["explicit", "interactive", "skip", "defer", "script"] {
        let root = tempfile::tempdir().unwrap();
        let output = root.path().join("backup");
        let (log, guard) =
            SessionLog::open_lossless_for_test(Some(root.path().join("logs")), Severity::Trace);
        let trace = Trace::with_log(&log, Endpoint::Podxt);
        let accepted = matches!(decision, "explicit" | "interactive");
        let mut links = vec![pod(locker_read_steps())];
        if accepted {
            let mut sweep = pod_start();
            sweep.extend(podxt::Location::all(&podxt::BankKind::ALL).map(|slot| {
                (
                    podxt::PodxtRequest::Stored(slot).bytes(),
                    Some(tone_reply()),
                )
            }));
            sweep.push(tone());
            links.push(pod(sweep));
        }
        let mut backend = CaptureBackend::new(links);
        backend.preferences = Some(root.path().join("editor-preferences.txt"));
        let mut args = ["2B", "1A", "--yes", "--confirm", "--unit", "podxt:8-2.2"]
            .map(str::to_owned)
            .to_vec();
        let mut input = Cursor::new(String::new());
        match decision {
            "explicit" => args.extend(["--startup-backup".into(), output.to_str().unwrap().into()]),
            "skip" => args.push("--skip-startup-backup".into()),
            "defer" => input = Cursor::new("\n".into()),
            "interactive" => input = Cursor::new(format!("y\n{}\n", output.display())),
            _ => {}
        }
        let mut hints = Vec::new();
        let mut locker = Locker::default();
        let summary = locker
            .read_attached(
                ReadSlots::Direct(&args),
                &trace,
                || {
                    let mut bridges = fixture();
                    let mut selected = bridges[0].clone();
                    selected.id = "8-2.2".into();
                    let location = selected.location.as_mut().unwrap();
                    location.path = "8-2.2".into();
                    location.address = 9;
                    bridges.push(selected);
                    Ok(bridges)
                },
                &backend,
                Some(root.path()),
                DownloadTerminal {
                    initial: None,
                    input: matches!(decision, "interactive" | "defer")
                        .then_some(&mut input as &mut dyn std::io::BufRead),
                    errors: &mut hints,
                },
            )
            .unwrap();
        assert_eq!(summary, "Read 2 device slots.\n");
        assert_eq!(
            backend.state.opened.borrow().as_slice(),
            vec![("8-2.2".to_owned(), ProductProfile::PodxtLive); if accepted { 2 } else { 1 }]
        );
        backend.assert_finished(if accepted { 2 } else { 1 });
        assert_eq!(output.exists(), accepted);
        assert_eq!(
            crate::startup_backup_decided(root.path(), "podxt"),
            accepted || decision == "skip"
        );
        let status = locker
            .command(&["status".into()], || panic!(), &trace)
            .unwrap();
        let crate::cli_device::locker::Output::Text(status) = status else {
            panic!()
        };
        assert!(status.contains("2B") && status.contains("1A"));
        let hints = String::from_utf8(hints).unwrap();
        assert_eq!(hints.contains("Entries captured: 299."), accepted);
        assert_eq!(
            hints.contains("Back up the PODxt Live library?"),
            matches!(decision, "interactive" | "defer")
        );
        assert_eq!(hints.contains("To back up or skip"), decision == "script");

        drop(guard);
        let rows = std::fs::read_to_string(log.status().path.unwrap()).unwrap();
        let release = rows.find(r#""category":"checked_release""#).unwrap();
        let offer = rows.find(r#""phase":"startup_offer""#).unwrap();
        let read_logs: Vec<_> = rows
            .lines()
            .filter(|row| row.contains(r#""podxt_action":"read_library""#))
            .collect();
        let [admission, complete] = read_logs.as_slice() else {
            panic!("expected Locker admission and completion logs");
        };
        assert!(admission.contains(r#""disposition":"accepted""#));
        assert!(complete.contains(r#""disposition":"applied""#));
        assert!(rows.find(*admission).unwrap() < release);
        assert!(release < rows.find(*complete).unwrap() && rows.find(*complete).unwrap() < offer);
        assert_eq!(
            rows.contains(r#""phase":"startup_selection""#),
            accepted || decision == "skip"
        );
        assert_eq!(
            rows.contains(r#""phase":"startup_choice""#),
            accepted || decision == "skip"
        );
        if accepted {
            assert!(offer < rows.rfind(r#""category":"checked_release""#).unwrap());
        }
    }
}

#[test]
fn locker_read_withholds_startup_choice_without_consent_identity_or_release() {
    use crate::{
        cli_device::{
            DownloadTerminal,
            locker::{Locker, ReadSlots},
        },
        session_log::{SessionLog, Severity},
    };

    for failure in ["--yes", "--confirm", "identity", "release"] {
        let root = tempfile::tempdir().unwrap();
        let output = root.path().join("backup");
        let (log, guard) =
            SessionLog::open_lossless_for_test(Some(root.path().join("logs")), Severity::Trace);
        let trace = Trace::with_log(&log, Endpoint::Podxt);
        let missing_consent = failure.starts_with("--");
        let mut args: Vec<_> = [
            "2B",
            "1A",
            "--yes",
            "--confirm",
            "--startup-backup",
            output.to_str().unwrap(),
        ]
        .into_iter()
        .filter(|arg| *arg != failure)
        .map(str::to_owned)
        .collect();
        args.extend(["--unit".into(), "podxt:8-2.1".into()]);
        let mut wrong = pod_identity();
        wrong.1.as_mut().unwrap()[15] = 2;
        let links = match failure {
            "identity" => vec![pod(vec![wrong])],
            "release" => vec![pod(locker_read_steps())],
            _ => vec![],
        };
        let mut backend = CaptureBackend::new(links);
        if failure == "release" {
            backend.state.release_fails = Some(ProductProfile::PodxtLive);
        }
        let mut hints = Vec::new();
        let error = Locker::default()
            .read_attached(
                ReadSlots::Direct(&args),
                &trace,
                || {
                    assert!(!missing_consent, "discovery before consent");
                    Ok(fixture())
                },
                &backend,
                Some(root.path()),
                DownloadTerminal {
                    initial: None,
                    input: None,
                    errors: &mut hints,
                },
            )
            .unwrap_err();
        let expected = match failure {
            "identity" => "verified target is PODxt Live firmware 3.01",
            "release" => "Checked release failed",
            _ => "both --yes and --confirm",
        };
        assert!(error.contains(expected), "{failure}: {error}");
        backend.assert_finished(usize::from(!missing_consent));
        assert!(hints.is_empty());
        assert!(!output.exists() && !crate::startup_backup_decided(root.path(), "podxt"));
        drop(guard);
        let rows = std::fs::read_to_string(log.status().path.unwrap()).unwrap();
        assert!(!rows.contains(r#""phase":"startup_offer""#));
    }
}

fn revert_locker(root: &FilePath, trace: &Trace) -> crate::cli_device::locker::Locker {
    let baseline = super::store::backup(root);
    let mut locker = crate::cli_device::locker::Locker::default();
    let commands = [
        ["load-backup", baseline.to_str().unwrap(), ""],
        ["rename", "1A", "Draft A"],
        ["rename", "2B", "Draft B"],
        ["rename", "3C", "Other draft"],
    ];
    for command in commands {
        let args: Vec<_> = command
            .into_iter()
            .filter(|arg| !arg.is_empty())
            .map(str::to_owned)
            .collect();
        locker.command(&args, || panic!(), trace).unwrap();
    }
    locker
}

fn revert_status(locker: &mut crate::cli_device::locker::Locker, trace: &Trace) -> String {
    let crate::cli_device::locker::Output::Text(status) = locker
        .command(&["status".into()], || panic!(), trace)
        .unwrap()
    else {
        panic!("expected Locker status")
    };
    status
}

fn revert_inventory() -> Result<Vec<Bridge>, String> {
    let mut bridges = fixture();
    let mut selected = bridges[0].clone();
    selected.id = "8-2.2".into();
    let location = selected.location.as_mut().unwrap();
    location.path = "8-2.2".into();
    location.address = 9;
    bridges.push(selected);
    Ok(bridges)
}

fn revert_steps() -> Vec<Step> {
    // Revert reads in staging order even when the command names 2B first.
    let mut steps = locker_read_steps();
    steps.swap(1, 2);
    steps
}

#[test]
fn explicit_locker_revert_dispatches_startup_flags_only_for_named_slots() {
    let root = tempfile::tempdir().unwrap();
    let trace = Trace::begin(Endpoint::Podxt);
    let mut locker = revert_locker(root.path(), &trace);
    for (args, expected) in [
        (
            &[
                "revert",
                "slots",
                "1A",
                "--yes",
                "--confirm",
                "--skip-startup-backup",
            ][..],
            "require a supported USB build",
        ),
        (
            &[
                "revert",
                "staged",
                "--yes",
                "--confirm",
                "--skip-startup-backup",
            ],
            "Unexpected device argument",
        ),
        (
            &[
                "revert",
                "selected",
                "--yes",
                "--confirm",
                "--startup-backup",
            ],
            "Unexpected device argument",
        ),
    ] {
        let args: Vec<_> = args.iter().map(|arg| (*arg).to_owned()).collect();
        let Err(error) = locker.command(&args, || panic!(), &trace) else {
            panic!("unexpected device command success");
        };
        assert!(error.contains(expected), "{args:?}: {error}");
    }
}

#[test]
fn explicit_locker_revert_offers_only_after_completion_and_keeps_the_revert() {
    use crate::{
        cli_device::{DownloadTerminal, locker::ReadSlots},
        session_log::{SessionLog, Severity},
    };
    use std::io::Cursor;

    for choice in ["backup", "skip", "defer", "remembered", "backup failure"] {
        let root = tempfile::tempdir().unwrap();
        let path = root.path();
        let output = path.join("new-backup");
        let (log, guard) =
            SessionLog::open_lossless_for_test(Some(path.join("logs")), Severity::Trace);
        let trace = Trace::with_log(&log, Endpoint::Podxt);
        let mut locker = revert_locker(path, &trace);
        let mut args = ["2B", "1A", "--yes", "--confirm", "--unit", "podxt:8-2.2"]
            .map(str::to_owned)
            .to_vec();
        let mut links = vec![pod(revert_steps())];
        match choice {
            "backup" | "backup failure" => {
                args.extend(["--startup-backup".into(), output.to_str().unwrap().into()]);
                if choice == "backup" {
                    let mut sweep = pod_start();
                    sweep.extend(podxt::Location::all(&podxt::BankKind::ALL).map(|slot| {
                        (
                            podxt::PodxtRequest::Stored(slot).bytes(),
                            Some(tone_reply()),
                        )
                    }));
                    sweep.push(tone());
                    links.push(pod(sweep));
                } else {
                    std::fs::write(&output, b"occupied").unwrap();
                }
            }
            "skip" => args.push("--skip-startup-backup".into()),
            "remembered" => {
                crate::remember_startup_backup_offer(path, &[("podxt", false)]).unwrap()
            }
            _ => {}
        }
        let releases = links.len();
        let mut backend = CaptureBackend::new(links);
        backend.preferences = Some(path.join("editor-preferences.txt"));
        let mut input = Cursor::new(b"\n");
        let mut notes = Vec::new();
        let result = locker.read_attached(
            ReadSlots::Revert(&args),
            &trace,
            revert_inventory,
            &backend,
            Some(path),
            DownloadTerminal {
                initial: None,
                input: (choice == "defer").then_some(&mut input as &mut dyn std::io::BufRead),
                errors: &mut notes,
            },
        );
        backend.assert_finished(releases);
        assert_eq!(
            backend.state.opened.borrow().as_slice(),
            vec![("8-2.2".to_owned(), ProductProfile::PodxtLive); releases]
        );
        let status = revert_status(&mut locker, &trace);
        assert!(
            status.contains("1A · \"Stage\"") && status.contains("2B · \"Stage\""),
            "{status}"
        );
        assert!(status.contains("3C · staged · \"Other draft\""), "{status}");
        if choice == "backup failure" {
            assert!(
                result
                    .unwrap_err()
                    .starts_with("Read 2 device slots. Startup backup:")
            );
            assert_eq!(std::fs::read(&output).unwrap(), b"occupied");
        } else {
            assert_eq!(result.unwrap(), "Read 2 device slots.\n");
        }
        let notes = String::from_utf8(notes).unwrap();
        assert_eq!(notes.contains("Entries captured: 299."), choice == "backup");
        assert_eq!(
            notes.contains("Back up the PODxt Live library?"),
            choice == "defer"
        );
        if matches!(choice, "skip" | "remembered") {
            assert!(notes.is_empty());
        }
        assert_eq!(
            crate::startup_backup_decided(path, "podxt"),
            matches!(choice, "backup" | "skip" | "remembered")
        );
        drop(guard);
        let rows = std::fs::read_to_string(log.status().path.unwrap()).unwrap();
        let offer = rows.find(r#""phase":"startup_offer""#);
        assert_eq!(offer.is_some(), choice != "remembered");
        if let Some(offer) = offer {
            let release = rows.find(r#""category":"checked_release""#).unwrap();
            let applied = rows
                .lines()
                .find(|line| {
                    line.contains(r#""podxt_action":"revert_selected_slot""#)
                        && line.contains(r#""disposition":"applied""#)
                })
                .unwrap();
            assert!(release < rows.find(applied).unwrap() && rows.find(applied).unwrap() < offer);
        }
    }
}

#[test]
fn explicit_locker_revert_withholds_offer_without_full_success() {
    use crate::{
        cli_device::{DownloadTerminal, locker::ReadSlots},
        session_log::{SessionLog, Severity},
    };

    for failure in [
        "partial",
        "cancelled",
        "identity",
        "release",
        "attachment",
        "consent",
        "empty",
    ] {
        let root = tempfile::tempdir().unwrap();
        let path = root.path();
        let output = path.join("new-backup");
        let (log, guard) =
            SessionLog::open_lossless_for_test(Some(path.join("logs")), Severity::Trace);
        let trace = Trace::with_log(&log, Endpoint::Podxt);
        let mut locker = revert_locker(path, &trace);
        let mut steps = revert_steps();
        if failure == "attachment" {
            let prior = CaptureBackend::new(vec![pod(locker_read_steps())]);
            locker
                .read_attached(
                    ReadSlots::Direct(&[
                        "2B".into(),
                        "1A".into(),
                        "--yes".into(),
                        "--confirm".into(),
                    ]),
                    &trace,
                    || Ok(fixture()),
                    &prior,
                    None,
                    DownloadTerminal {
                        initial: None,
                        input: None,
                        errors: &mut Vec::new(),
                    },
                )
                .unwrap();
            prior.assert_finished(1);
        }
        match failure {
            "partial" => {
                let (request, _) = steps.pop().unwrap();
                steps.extend(std::iter::repeat_n((request, None), 3));
            }
            "cancelled" => steps.truncate(2),
            "identity" => {
                steps.truncate(1);
                steps[0].1.as_mut().unwrap()[15] = 2;
            }
            "attachment" | "consent" | "empty" => steps.clear(),
            _ => {}
        }
        let opens = usize::from(!steps.is_empty());
        let mut backend = CaptureBackend::new(if steps.is_empty() {
            vec![]
        } else {
            vec![pod(steps)]
        });
        if failure == "cancelled" {
            backend.state.cancel_on =
                Some(podxt::PodxtRequest::Stored(super::recall::channel("1A")).bytes());
        } else if failure == "release" {
            backend.state.release_fails = Some(ProductProfile::PodxtLive);
        }
        let args: Vec<_> = [
            if failure == "empty" { "4A" } else { "2B" },
            if failure == "empty" { "4B" } else { "1A" },
            "--yes",
            "--confirm",
            "--unit",
            "podxt:8-2.2",
            "--startup-backup",
            output.to_str().unwrap(),
        ]
        .into_iter()
        .filter(|arg| !(failure == "consent" && *arg == "--confirm"))
        .map(str::to_owned)
        .collect();
        let mut notes = Vec::new();
        let error = locker
            .read_attached(
                ReadSlots::Revert(&args),
                &trace,
                || {
                    assert!(
                        !matches!(failure, "consent" | "empty"),
                        "discovery before command admission"
                    );
                    revert_inventory()
                },
                &backend,
                Some(path),
                DownloadTerminal {
                    initial: None,
                    input: None,
                    errors: &mut notes,
                },
            )
            .unwrap_err();
        let expected = match failure {
            "partial" => "No stored reply for 2B",
            "cancelled" => "cancelled",
            "identity" => "verified target is PODxt Live firmware 3.01",
            "release" => "Checked release failed",
            "attachment" => "different attachment",
            "empty" => "No modified slots",
            _ => "both --yes and --confirm",
        };
        assert!(error.contains(expected), "{failure}: {error}");
        backend.assert_finished(opens);
        assert!(notes.is_empty() && !output.exists());
        assert!(!crate::startup_backup_decided(path, "podxt"));
        let status = revert_status(&mut locker, &trace);
        if matches!(failure, "partial" | "cancelled") {
            assert!(
                status.contains("1A · \"Stage\"") && status.contains("2B · staged"),
                "{status}"
            );
        }
        assert!(status.contains("3C · staged"), "{status}");
        drop(guard);
        let rows = std::fs::read_to_string(log.status().path.unwrap()).unwrap();
        assert!(!rows.contains(r#""phase":"startup_offer""#));
    }
}
