use super::*;

mod locker;
mod recall;
mod store;
use WorkbenchCommand as W;
use line6_devices::{
    family::podxt,
    session::{Path, Request as _, RouteClass},
};
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    time::Duration,
};

type Exchange = (Vec<u8>, Option<Vec<u8>>);

mod podxt_diagnostics;
mod podxt_edits;
#[cfg(all(feature = "usb", any(target_os = "linux", target_os = "macos")))]
mod podxt_retained;
mod podxt_review;
mod podxt_sessions;
#[cfg(feature = "usb")]
mod try_tone;
mod variax_sync;

#[derive(Default)]
struct Fake {
    opened: RefCell<Vec<(String, ProductProfile)>>,
    closed: Cell<usize>,
    cancelled: Cell<bool>,
    cancel_on: Option<Vec<u8>>,
    cancel_path: Option<Path>,
    refused: bool,
    unverified_pod: bool,
    recall: Option<recall::Scenario>,
    pod_script: RefCell<Option<Vec<Exchange>>>,
    store: Option<store::Scenario>,
    unverified_guitar: bool,
    guitar_identity_read_fails: bool,
    guitar_script: RefCell<Option<Vec<Exchange>>>,
    preset_select: Option<(u8, bool)>,
    podxt_select: Option<u8>,
    preset_sent: Cell<bool>,
    guitar_script_active: Cell<bool>,
    pauses: RefCell<Vec<Duration>>,
    upload_ended: Cell<Option<Duration>>,
    store_delays: RefCell<Vec<Duration>>,
    release_fails: Option<ProductProfile>,
    #[cfg(feature = "usb")]
    read: Read,
    #[cfg(feature = "usb")]
    session_off_fails: bool,
}

#[cfg(feature = "usb")]
#[derive(Default, PartialEq, Eq)]
enum Read {
    #[default]
    Identity,
    Current,
    Incomplete,
    Cancel,
}

struct Script<'a> {
    fake: &'a Fake,
    path: Path,
    route: RouteClass,
    steps: VecDeque<Exchange>,
    queued: Option<Vec<u8>>,
    elapsed: Duration,
}

impl Link for Script<'_> {
    fn path(&self) -> Path {
        self.path
    }
    fn route_class(&self) -> RouteClass {
        self.route
    }
    fn write(&mut self, bytes: &[u8]) -> Result<(), String> {
        let (expected, reply) = self.steps.pop_front().expect("unexpected device request");
        assert_eq!(bytes, expected);
        self.queued = reply;
        if let Some((program, fails)) = self.fake.preset_select
            && self.path == Path::VariaxViaPodxt
            && bytes == [0xc0, program]
        {
            self.fake.preset_sent.set(true);
            if fails {
                return Err("Fake Program Change failed.".into());
            }
        }
        if self.path == Path::PodxtMidi
            && self
                .fake
                .podxt_select
                .is_some_and(|program| bytes == [0xc0, program])
        {
            self.fake.preset_sent.set(true);
        }
        if self.path == Path::VariaxViaPodxt && self.fake.guitar_script_active.get() {
            if bytes.len() > 8 && bytes.last() == Some(&0xf7) {
                self.fake.upload_ended.set(Some(self.elapsed));
            }
            if matches!(bytes, [0x61, _]) {
                let ended = self.fake.upload_ended.take().expect("full upload");
                self.fake
                    .store_delays
                    .borrow_mut()
                    .push(self.elapsed - ended);
            }
        }
        if (self.fake.cancel_on.as_deref() == Some(bytes)
            && self.fake.cancel_path.is_none_or(|path| path == self.path))
            || self
                .fake
                .recall
                .is_some_and(|scenario| scenario.cancel_on(bytes))
            || self
                .fake
                .store
                .is_some_and(|scenario| scenario.cancel_on(bytes))
        {
            self.fake.cancelled.set(true);
        }
        #[cfg(feature = "usb")]
        if self.fake.session_off_fails && bytes == variax::VariaxRequest::SessionOff.bytes() {
            return Err("Fake session off write failed.".into());
        }
        #[cfg(feature = "usb")]
        if self.fake.read == Read::Cancel && bytes == variax::VariaxRequest::Metadata1.bytes() {
            self.fake.cancelled.set(true);
        }
        Ok(())
    }
    fn read(&mut self, wait: Duration) -> Result<Option<Vec<u8>>, String> {
        assert!(
            !self.fake.preset_sent.get(),
            "selection must not read after sending"
        );
        if self.path == Path::VariaxViaPodxt && self.fake.guitar_identity_read_fails {
            return Err("Fake guitar identity read failed.".into());
        }
        self.elapsed += wait;
        Ok(self.queued.take())
    }
    fn elapsed(&self) -> Duration {
        self.elapsed
    }
    fn pause(&mut self, duration: Duration) {
        assert!(
            !self.fake.preset_sent.get(),
            "selection must not wait after sending"
        );
        self.elapsed += duration;
        self.fake.pauses.borrow_mut().push(duration);
    }
}

impl Backend for Fake {
    type Lease = ();

    fn begin(&self) -> Result<(), Failure> {
        Ok(())
    }
    fn stopping(&self) -> bool {
        self.cancelled.get()
    }

    fn with_link<T>(
        &self,
        _: &(),
        location: &Location,
        profile: ProductProfile,
        trace: &Trace,
        read: impl FnOnce(&mut dyn Link) -> Result<T, Failure>,
    ) -> Result<T, Failure> {
        assert!((1..128).contains(&location.address));
        #[cfg(feature = "usb")]
        let read_settings = self.opened.borrow().iter().any(|(path, previous)| {
            *previous == ProductProfile::Variax600 && path == &location.path
        });
        self.opened
            .borrow_mut()
            .push((location.path.clone(), profile));
        if self.refused {
            return Err(Failure::refused("Fake open refused."));
        }
        let guitar_script =
            profile == ProductProfile::Variax600 && self.guitar_script.borrow().is_some();
        self.guitar_script_active.set(guitar_script);
        let (path, steps) = if profile == ProductProfile::PodxtLive {
            let mut identity = crate::identity_stage::bridge_reply();
            if self.unverified_pod {
                identity[15] = 2;
            }
            let steps = if let Some(script) = self.pod_script.borrow_mut().take() {
                script
            } else if let Some(scenario) = self.recall {
                scenario.steps(identity)
            } else if let Some(scenario) = self.store {
                scenario.steps(identity)
            } else {
                vec![(podxt::PodxtRequest::Identity.bytes(), Some(identity))]
            };
            (Path::PodxtMidi, steps)
        } else {
            let mut identity = crate::identity_stage::guitar_reply();
            if self.unverified_guitar {
                identity[15] = b'1';
            }
            let steps = vec![(variax::VariaxRequest::Identity.bytes(), Some(identity))];
            #[cfg(feature = "usb")]
            let steps = {
                use variax::VariaxRequest::*;
                let mut steps = steps;
                if read_settings && self.read != Read::Identity && !self.unverified_guitar {
                    steps.push((SessionOn.bytes(), None));
                    steps.push((Metadata1.bytes(), Some(metadata_reply())));
                    if self.read != Read::Cancel {
                        steps.push((
                            Metadata2.bytes(),
                            (self.read != Read::Incomplete).then(metadata_reply),
                        ));
                    }
                    steps.push((SessionOff.bytes(), None));
                }
                steps
            };
            let mut steps = steps;
            if let Some(script) = self.guitar_script.borrow_mut().take() {
                steps.extend(script);
            }
            if let Some((program, _)) = self.preset_select {
                steps.push((vec![0xc0, program], None));
            }
            (Path::VariaxViaPodxt, steps)
        };
        checked_link(
            Script {
                fake: self,
                path,
                route: RouteClass::Unspecified,
                steps: steps.into(),
                queued: None,
                elapsed: Duration::ZERO,
            },
            trace,
            read,
            |link| {
                assert!(link.steps.is_empty(), "missing requests: {:?}", link.steps);
                link.fake.closed.set(link.fake.closed.get() + 1);
                #[cfg(feature = "usb")]
                let release_fails = link.fake.release_fails == Some(profile)
                    && (profile == ProductProfile::PodxtLive
                        || read_settings
                        || guitar_script
                        || self.preset_select.is_some());
                #[cfg(not(feature = "usb"))]
                let release_fails = link.fake.release_fails == Some(profile);
                if release_fails {
                    Err("Fake release failed.".into())
                } else {
                    Ok(())
                }
            },
        )
    }
}

#[cfg(feature = "usb")]
fn metadata_reply() -> Vec<u8> {
    let mut reply = vec![0xf0, 0, 1, 0x0c, 7, 4, 0x3c];
    reply.extend(crate::encode_word(u32::from_be_bytes([0, b'R', b'i', b'g'])).unwrap());
    reply.resize(199, 0);
    reply.push(0xf7);
    reply
}

fn fixture() -> Vec<Bridge> {
    vec![Bridge {
        standalone_variax: false,
        id: "8-2.1".into(),
        location: Some(Location {
            standalone_variax: false,
            path: "8-2.1".into(),
            address: 7,
        }),
        detail: None,
    }]
}

fn invoke(
    command: W,
    args: &[&str],
    fake: &Fake,
    inventory: impl FnOnce() -> Vec<Bridge>,
) -> Report {
    let args: Vec<_> = args.iter().map(OsString::from).collect();
    let request = parse(command, &args).unwrap();
    run(
        &request,
        &Trace::begin(Endpoint::Workbench),
        || Ok(inventory()),
        fake,
    )
}

#[test]
fn variax_select_requires_consent_and_confirmation_before_discovery() {
    for flags in [&[][..], &["--yes"][..], &["--confirm"][..]] {
        let args = ["Custom 1", "3"]
            .into_iter()
            .chain(flags.iter().copied())
            .collect::<Vec<_>>();
        let fake = Fake::default();
        let report = invoke(W::DeviceSelectVariax, &args, &fake, || {
            panic!("must stop before discovery")
        });
        assert_eq!(report.error.unwrap().to_string(), VARIAX_SELECT_CONSENT);
        assert!(fake.opened.borrow().is_empty());
    }
}

#[test]
fn variax_select_verifies_both_identities_then_sends_one_pc_and_reports_release() {
    let args = ["Custom 1", "3", "--yes", "--confirm"];
    let request = parse(W::DeviceSelectVariax, &args.map(OsString::from)).unwrap();
    let Action::SelectVariax(preset) = request.action else {
        panic!("expected preset selection");
    };
    assert_eq!(preset, variax::Preset::new(0, 2).unwrap());
    for (send_fails, release_fails, expected) in [
        (false, false, State::Sent),
        (true, false, State::Incomplete),
        (false, true, State::CleanupFailed),
    ] {
        let fake = Fake {
            preset_select: Some((2, send_fails)),
            release_fails: release_fails.then_some(ProductProfile::Variax600),
            ..Fake::default()
        };
        let report = invoke(W::DeviceSelectVariax, &args, &fake, fixture);
        assert_eq!(report.units[0].state, expected);
        assert_eq!(report.error.is_none(), expected == State::Sent);
        assert_eq!(
            fake.opened.borrow().as_slice(),
            [
                ("8-2.1".into(), ProductProfile::PodxtLive),
                ("8-2.1".into(), ProductProfile::Variax600),
            ]
        );
        assert_eq!(report.units[0].firmware.as_deref(), Some("3.10"));
        assert_eq!(fake.closed.get(), 2);
    }
}

#[test]
fn variax_select_refuses_unverified_bridge_without_opening_guitar() {
    let args = ["Custom 1", "3", "--yes", "--confirm"].map(OsString::from);
    let request = parse(W::DeviceSelectVariax, &args).unwrap();
    let Action::SelectVariax(preset) = request.action else {
        panic!("expected preset selection");
    };
    let fake = Fake {
        unverified_pod: true,
        ..Fake::default()
    };
    let report = variax_select::select_on(
        &request,
        preset,
        &Trace::begin(Endpoint::Variax),
        || Ok(fixture()),
        &fake,
    )
    .unwrap();
    assert!(report.error.is_some());
    assert_eq!(report.units[0].state, State::Unverified);
    assert!(
        report.units[0]
            .detail
            .as_deref()
            .unwrap()
            .contains("Bridge identity is unverified")
    );
    assert_eq!(
        fake.opened.borrow().as_slice(),
        [("8-2.1".into(), ProductProfile::PodxtLive)]
    );
    assert_eq!(fake.closed.get(), 1);
}

#[test]
fn variax_select_refuses_failed_or_unverified_guitar_identity_without_sending_pc() {
    let args = ["Custom 1", "3", "--yes", "--confirm"].map(OsString::from);
    let request = parse(W::DeviceSelectVariax, &args).unwrap();
    let Action::SelectVariax(preset) = request.action else {
        panic!("expected preset selection");
    };
    for (failed, expected, detail) in [
        (true, State::Incomplete, "Fake guitar identity read failed"),
        (false, State::Unverified, "reports firmware 3.11"),
    ] {
        let fake = Fake {
            guitar_identity_read_fails: failed,
            unverified_guitar: !failed,
            ..Fake::default()
        };
        let report = variax_select::select_on(
            &request,
            preset,
            &Trace::begin(Endpoint::Variax),
            || Ok(fixture()),
            &fake,
        )
        .unwrap();
        assert!(report.error.is_some());
        assert_eq!(report.units[0].state, expected);
        assert!(report.units[0].detail.as_deref().unwrap().contains(detail));
        assert_eq!(
            fake.opened.borrow().as_slice(),
            [
                ("8-2.1".into(), ProductProfile::PodxtLive),
                ("8-2.1".into(), ProductProfile::Variax600),
            ]
        );
        assert_eq!(fake.closed.get(), 2);
    }
}

#[test]
fn passive_list_distinguishes_usb_observation_from_a_possible_guitar() {
    let json: serde_json::Value =
        serde_json::from_str(&list(&fixture()).render(true).unwrap()).unwrap();
    assert_eq!(json["units"][0]["id"], "podxt:8-2.1");
    assert_eq!(json["units"][0]["state"], "observed");
    assert_eq!(json["units"][1]["id"], "variax:8-2.1");
    assert_eq!(json["units"][1]["state"], "bridge_candidate");
    assert!(json["units"][1]["firmware"].is_null());
    assert_eq!(json["units"][1]["operations"], serde_json::json!([]));
}

#[test]
fn verified_status_reports_both_routes_and_checked_releases() {
    let fake = Fake::default();
    let result = invoke(W::DeviceStatus, &["--yes", "--json"], &fake, fixture);
    assert!(result.error.is_none(), "{result:?}");
    assert_eq!(fake.opened.borrow().len(), 2);
    assert_eq!(fake.closed.get(), 2);
    assert_eq!(result.units[0].firmware.as_deref(), Some("3.01"));
    assert_eq!(result.units[1].firmware.as_deref(), Some("3.10"));
    assert!(
        result
            .units
            .iter()
            .all(|unit| unit.state == State::Verified)
    );
    assert_ne!(result.units[0].route, result.units[1].route);
    assert!(result.units[1].operations.contains(&"device status"));
}

#[test]
fn unverified_podxt_firmware_blocks_the_guitar_route() {
    let fake = Fake {
        unverified_pod: true,
        ..Fake::default()
    };
    let result = invoke(W::DeviceStatus, &["--yes"], &fake, fixture);
    assert!(result.error.is_some());
    assert_eq!(fake.opened.borrow().len(), 1);
    assert_eq!(fake.closed.get(), 1);
    assert_eq!(result.units[0].state, State::Unverified);
    assert_eq!(result.units[0].firmware.as_deref(), Some("3.02"));
    assert!(result.units[0].operations.is_empty());
}

#[test]
fn unverified_guitar_firmware_is_reported_without_read_capabilities() {
    let fake = Fake {
        unverified_guitar: true,
        ..Fake::default()
    };
    let result = invoke(W::DeviceStatus, &["variax", "--yes"], &fake, fixture);
    assert_eq!(fake.closed.get(), 2);
    assert_eq!(result.units[0].state, State::Unverified);
    assert_eq!(result.units[0].firmware.as_deref(), Some("3.11"));
    assert!(result.units[0].operations.is_empty());
}

#[test]
fn default_no_never_discovers_and_refused_open_never_runs_the_exchange() {
    let fake = Fake {
        refused: true,
        ..Fake::default()
    };
    let result = invoke(W::DeviceStatus, &["podxt"], &fake, || {
        panic!("scanned without consent")
    });
    assert_eq!(result.error.as_deref(), Some(CONSENT));
    assert!(fake.opened.borrow().is_empty());
    let result = invoke(W::DeviceStatus, &["podxt", "--yes"], &fake, fixture);
    assert_eq!(result.units[0].state, State::Refused);
    assert_eq!(fake.closed.get(), 0);
}

#[test]
fn refuses_ambiguous_units_and_selects_only_the_requested_bridge() {
    let fake = Fake::default();
    let inventory = || {
        let mut bridges = fixture();
        bridges.push(Bridge {
            standalone_variax: false,
            id: "8-3".into(),
            location: Some(Location {
                standalone_variax: false,
                path: "8-3".into(),
                address: 8,
            }),
            detail: None,
        });
        bridges
    };
    for args in [
        &["--yes"][..],
        &["podxt", "--yes"],
        &["variax", "--unit", "podxt:8-3", "--yes"],
    ] {
        let result = invoke(W::DeviceStatus, args, &fake, inventory);
        assert!(result.error.is_some(), "{result:?}");
        assert!(fake.opened.borrow().is_empty());
    }
    let result = invoke(
        W::DeviceStatus,
        &["--unit", "variax:8-3", "--yes"],
        &fake,
        inventory,
    );
    assert!(result.error.is_none(), "{result:?}");
    assert_eq!(result.units[0].id, "variax:8-3");
    assert_eq!(
        *fake.opened.borrow(),
        [
            ("8-3".into(), ProductProfile::PodxtLive),
            ("8-3".into(), ProductProfile::Variax600)
        ]
    );
}

#[test]
fn release_failure_prevents_verified_publication() {
    let fake = Fake {
        release_fails: Some(ProductProfile::PodxtLive),
        ..Fake::default()
    };
    let result = invoke(W::DeviceStatus, &["--yes"], &fake, fixture);
    assert_eq!(fake.closed.get(), 1);
    assert_eq!(result.units[0].state, State::CleanupFailed);
    assert!(result.units[0].operations.is_empty());
    assert!(result.units[0].firmware.is_none());
}

#[test]
fn stops_before_open_when_already_cancelled() {
    let fake = Fake {
        cancelled: Cell::new(true),
        ..Fake::default()
    };
    let result = invoke(W::DeviceStatus, &["--yes"], &fake, fixture);
    assert_eq!(result.units[0].state, State::Cancelled);
    assert!(fake.opened.borrow().is_empty());
}

#[cfg(feature = "usb")]
#[test]
fn current_settings_requires_both_blocks_and_rejects_unverified_firmware() {
    for (read, unverified_guitar, expected) in [
        (Read::Current, false, State::Verified),
        (Read::Incomplete, false, State::Incomplete),
        (Read::Current, true, State::Unverified),
    ] {
        let fake = Fake {
            read,
            unverified_guitar,
            ..Fake::default()
        };
        let result = invoke(
            W::DeviceReadCurrent,
            &["variax", "--json", "--yes"],
            &fake,
            fixture,
        );
        assert_eq!(result.units[0].state, expected, "{result:?}");
        assert_eq!(fake.closed.get(), if unverified_guitar { 2 } else { 3 });
        if expected == State::Verified {
            let json: serde_json::Value =
                serde_json::from_str(&result.render(true).unwrap()).unwrap();
            assert_eq!(json["units"][0]["settings"]["name"], "Rig");
            assert_eq!(
                json["units"][0]["settings"]["scope"],
                "current_settings_metadata"
            );
            assert_eq!(
                json["units"][0]["settings"]["parameters"]["string1_tuning"],
                0
            );
        } else {
            assert!(result.units[0].settings.is_none());
        }
    }
}

#[cfg(feature = "usb")]
#[test]
fn cancel_during_settings_sends_session_off_and_checks_release() {
    for (session_off_fails, expected) in [(false, State::Cancelled), (true, State::CleanupFailed)] {
        let fake = Fake {
            read: Read::Cancel,
            session_off_fails,
            ..Fake::default()
        };
        let result = invoke(W::DeviceReadCurrent, &["variax", "--yes"], &fake, fixture);
        assert_eq!(fake.closed.get(), 3);
        assert_eq!(result.units[0].state, expected, "{result:?}");
        assert!(result.units[0].settings.is_none());
    }
}

#[cfg(target_os = "linux")]
#[test]
fn passive_discovery_uses_os_metadata_only() {
    let source = crate::device_probe::synthetic_podxt_live();
    let bridges = linux_inventory(&source, |_| Some(7)).unwrap();
    assert_eq!(bridges.len(), 1);
    assert_eq!(bridges[0].location.as_ref().unwrap().address, 7);
}

#[cfg(feature = "usb")]
#[test]
fn failed_settings_release_discards_a_complete_snapshot() {
    let fake = Fake {
        read: Read::Current,
        release_fails: Some(ProductProfile::Variax600),
        ..Fake::default()
    };
    let result = invoke(W::DeviceReadCurrent, &["variax", "--yes"], &fake, fixture);
    assert_eq!(fake.closed.get(), 3);
    assert_eq!(result.units[0].state, State::CleanupFailed, "{result:?}");
    assert!(result.units[0].settings.is_none());
}

#[cfg(feature = "usb")]
#[test]
fn cli_settings_log_records_consent_transport_and_release_without_values() {
    use crate::session_log::{SessionLog, Severity};
    let temp = tempfile::tempdir().unwrap();
    let (log, guard) =
        SessionLog::open_lossless_for_test(Some(temp.path().into()), Severity::Trace);
    let operation = Trace::with_log(&log, Endpoint::Workbench);
    let fake = Fake {
        read: Read::Current,
        ..Fake::default()
    };
    let request = parse(W::DeviceReadCurrent, &["variax".into(), "--yes".into()]).unwrap();
    assert!(
        run(&request, &operation, || Ok(fixture()), &fake)
            .error
            .is_none()
    );
    drop(guard);
    let logged = std::fs::read_to_string(log.status().path.unwrap()).unwrap();
    assert!(!logged.contains("8-2.1"));
    assert!(!logged.contains("string1_tuning"));
    assert!(!logged.contains("Rig"));
    assert!(logged.contains(r#""id":"consent""#));
    assert!(logged.contains(r#""request":"VariaxRead""#));
    let rows: Vec<serde_json::Value> = logged
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(
        rows.iter()
            .filter(|row| row["category"] == "checked_release" && row["success"] == true)
            .count(),
        3
    );
}

#[test]
fn backup_parser_leaves_the_default_folder_to_the_shared_workflow() {
    let request = parse(W::DeviceBackup, &["podxt".into(), "--yes".into()]).unwrap();
    assert!(request.output.is_none());
    assert_eq!(request.family, Some(DeviceFamily::PodXt));
}

#[test]
fn parser_rejects_bad_or_duplicate_selectors_before_workflow() {
    for (command, args) in [
        (W::DeviceList, &["--yes"][..]),
        (W::DeviceStatus, &["--unit", "--yes"]),
        (W::DeviceStatus, &["podxt", "variax"]),
        (W::DeviceStatus, &["--json", "--json"]),
        (W::DeviceReadCurrent, &["hd500x", "--yes"]),
        (W::DeviceBackup, &["--yes"]),
        (W::DeviceBackup, &["variax", "--output", "--yes"]),
        (W::DeviceStatus, &["--output", "somewhere"]),
        (W::DeviceRecall, &["podxt"]),
        (W::DeviceRecall, &["variax", "1A"]),
        (W::DeviceRecall, &["podxt", "33A"]),
        (W::DeviceRecall, &["podxt", "é"]),
        (W::DeviceRecall, &["podxt", "1A", "--confirm", "--confirm"]),
        (W::DeviceStore, &["podxt", "--yes", "--confirm"]),
        (W::DeviceStore, &["podxt", "33A", "backup"]),
        (
            W::DeviceStore,
            &["podxt", "1A", "backup", "--confirm", "--confirm"],
        ),
        (W::DeviceStore, &["variax", "1A", "backup"]),
    ] {
        assert!(
            parse(
                command,
                &args.iter().map(OsString::from).collect::<Vec<_>>()
            )
            .is_err()
        );
    }
}

#[cfg(all(feature = "usb", any(target_os = "linux", target_os = "macos")))]
mod captures;

#[test]
fn device_json_payloads_match_schema_one() {
    use serde_json::json;
    let bridge = fixture().remove(0);
    let pod = || {
        let mut row = bridge.report(ProductProfile::PodxtLive);
        row.state = State::Verified;
        row.firmware = Some("3.01".into());
        row
    };
    let guitar = || {
        let mut row = bridge.report(ProductProfile::Variax600);
        row.state = State::Verified;
        row.firmware = Some("3.10".into());
        row
    };
    let single = |row| Report {
        units: vec![row],
        error: None,
    };
    let mut current_guitar = guitar();
    current_guitar.settings = Some(Settings {
        scope: "current preset settings",
        name: "Test model".into(),
        parameters: [
            ("enabled", json!(true)),
            ("level", json!(0.5)),
            ("position", json!(2)),
        ]
        .into(),
    });
    let mut current_pod = pod();
    current_pod.tone = Some(ToneReport {
        name: "Test tone".into(),
        summary: vec!["Test summary".into()],
        controller_values: vec![0, 127],
    });
    let mut partial_backup = guitar();
    partial_backup.state = State::Incomplete;
    partial_backup.detail = Some("Backup stopped after one entry.".into());
    partial_backup.backup = Some(BackupReport {
        path: PathBuf::from("backup"),
        complete: false,
        captured_entries: 1,
    });
    let mut recall = pod();
    recall.recall = Some(Recall {
        channel: "1B".into(),
        tone: "Test tone".into(),
        linked_variax: "Spank 1".into(),
    });
    let mut stored = guitar();
    stored.variax_recall = Some(VariaxRecall::Stored {
        bank: "Spank",
        slot: 1,
    });
    let mut linked = guitar();
    linked.variax_recall = Some(VariaxRecall::Linked {
        channel: "1B".into(),
        model: "Spank 1".into(),
    });
    let mut store = pod();
    store.stored_slot = Some("1B".into());
    let mut sync = guitar();
    sync.variax_sync = Some(crate::cli_device::variax_sync::ResultRow {
        #[cfg(all(test, feature = "test-support"))]
        electric: None,
        verified: vec![(2, 0)],
        pending: vec![],
        store_unknown: false,
        reloaded_banks: vec![],
        sent_banks: vec![],
        bank_store_unknown: false,
        output: Some("updated.vwb".into()),
    });
    let edit = |staged| {
        let mut row = pod();
        if staged {
            row.state = State::Staged;
        }
        row.edit = Some(crate::cli_device::podxt_edit::ResultRow {
            control: "Drive",
            channel: "1B".into(),
            before: 10,
            requested: 12,
            observed: (!staged).then_some(12),
            unsaved: !staged,
        });
        single(row)
    };
    let results = [
        ("list", list(&fixture())),
        ("status", single(pod())),
        ("current_variax", single(current_guitar)),
        ("current_podxt", single(current_pod)),
        (
            "partial_backup",
            Report {
                units: vec![partial_backup],
                error: Some("Backup incomplete.".into()),
            },
        ),
        ("recall_podxt", single(recall)),
        ("recall_variax", single(stored)),
        ("recall_linked", single(linked)),
        ("store", single(store)),
        ("variax_slots", single(sync)),
        ("stage", edit(true)),
        ("edit", edit(false)),
    ];
    let actual = results
        .iter()
        .map(|(name, report)| {
            (
                *name,
                serde_json::from_str::<serde_json::Value>(&report.render(true).unwrap()).unwrap(),
            )
        })
        .collect::<std::collections::BTreeMap<_, _>>();
    let fixture = include_str!("../../../tests/fixtures/cli-json/devices-v1.json");
    let expected = if cfg!(target_os = "macos") {
        fixture
            .replace(
                "Linux ALSA raw MIDI via PODxt Live USB",
                "macOS USB interface 0",
            )
            .replace(
                "Linux USB interface 1 via PODxt Live",
                "macOS USB interface 1 via PODxt Live",
            )
    } else {
        fixture.to_owned()
    };
    assert_eq!(actual, serde_json::from_str(&expected).unwrap());
}

#[test]
fn standalone_variax_is_listed_once_and_explicit_selection_never_checks_a_podxt() {
    let direct = || {
        let mut devices = fixture();
        devices[0].standalone_variax = true;
        devices[0].location.as_mut().unwrap().standalone_variax = true;
        devices
    };
    let report = list(&direct());
    assert_eq!(report.units.len(), 1);
    assert_eq!(report.units[0].family, "variax");
    assert!(report.units[0].route.contains("hardware untested"));

    let fake = Fake::default();
    let result = invoke(
        W::DeviceStatus,
        &["--yes", "--unit", "variax:8-2.1"],
        &fake,
        direct,
    );
    assert!(result.error.is_none(), "{result:?}");
    assert_eq!(result.units[0].state, State::Verified);
    assert_eq!(
        fake.opened.borrow().as_slice(),
        &[("8-2.1".into(), ProductProfile::Variax600)]
    );

    let mut mixed = direct();
    let mut pod = fixture().pop().unwrap();
    pod.id = "8-3".into();
    mixed.push(pod);
    let units = list(&mixed).units;
    assert_eq!(
        units.iter().map(|unit| unit.family).collect::<Vec<_>>(),
        ["variax", "podxt", "variax"]
    );
    assert_eq!(
        select_units(Some(DeviceFamily::PodXt), None, &units),
        Ok(vec![1])
    );
    assert_eq!(crate::cli_device::bridge_for(&mixed, 1).id, "8-3");
    assert!(select_units(Some(DeviceFamily::VariaxWorkbench), None, &units).is_err());
}

#[test]
fn variax_500_read_only_profile_admits_reads_but_not_other_actions() {
    use line6_devices::{family::Family, identity::Identity};
    let variax_500 = Identity {
        manufacturer: [0x00, 0x01, 0x0c],
        family: 7,
        member: 0,
        version: *b"0310",
    };
    let closed = Evidence::from_identity_with(&variax_500, Family::Variax, false);
    assert!(!closed.read_only);
    assert!(admitted_for_read(closed).notice.is_some());

    let open = Evidence::from_identity_with(&variax_500, Family::Variax, true);
    assert!(open.read_only && open.notice.is_some());
    let admitted = admitted_for_read(open);
    assert!(admitted.notice.is_none());
    assert_eq!(
        admitted.firmware.as_deref(),
        Some("3.10 (read-only test profile)")
    );

    let other = Identity {
        member: 1,
        ..variax_500.clone()
    };
    let other = Evidence::from_identity_with(&other, Family::Variax, true);
    assert!(!other.read_only);
    assert!(admitted_for_read(other).notice.is_some());

    let podxt = Identity {
        family: 3,
        member: 0,
        ..variax_500
    };
    assert!(!Evidence::from_identity_with(&podxt, Family::Podxt, true).read_only);
}

#[test]
fn variax_500_backup_report_publishes_the_read_only_identity() {
    use line6_devices::{family::Family, identity::Identity};
    // The #262 Windows run on 2026-12-22 read all 60 programs, then the
    // backup report refused the profile: it must publish as a read.
    let variax_500 = Identity {
        manufacturer: [0x00, 0x01, 0x0c],
        family: 7,
        member: 0,
        version: *b"0310",
    };
    let mut row = fixture().remove(0).report(ProductProfile::Variax600);
    let open = Evidence::from_identity_with(&variax_500, Family::Variax, true);
    assert!(publish_read_identity(&mut row, open, None).is_ok());
    assert_eq!(
        row.firmware.as_deref(),
        Some("3.10 (read-only test profile)")
    );
    let closed = Evidence::from_identity_with(&variax_500, Family::Variax, false);
    let refused = publish_read_identity(&mut row, closed, None).unwrap_err();
    assert_eq!(refused.state, State::Unverified);
}
