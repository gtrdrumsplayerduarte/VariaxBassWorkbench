use super::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::{cell::Cell, rc::Rc, sync::mpsc};
use variax_workbench::device_probe::{OsMetadataSource, SyntheticSysfs};

#[derive(Clone, Copy, PartialEq, Eq)]
enum InventoryState {
    Ready,
    RegistryFailure,
    InterfacesUnavailable,
    Detached,
}

struct UsbFixture(SyntheticSysfs, Rc<Cell<InventoryState>>, Option<u64>);

#[test]
fn passive_inventory_keeps_line6_candidates_without_admitting_unknown_products() {
    let mut usb = SyntheticSysfs::new();
    usb.add_device("1-1", 0x0e41, 0x4650, "PODxt Live", &[]);
    usb.add_device("1-2", 0x0e41, 0x534d, "Variax interface", &[]);
    usb.add_device("1-3", 0x0e41, 0x4152, "Alias", &[]);
    usb.add_device("1-4", 0x0e41, 0xffff, "Unknown", &[]);
    usb.add_device("1-5", 0x1234, 0x4650, "Other vendor", &[]);
    usb.add_device("1-6", 0x0e41, 0x414a, "POD X3", &[]);
    usb.add_device("1-7", 0x0e41, 0x414b, "POD X3 Live", &[]);
    usb.add_device("1-8", 0x0e41, 0x414c, "POD X3 Pro", &[]);
    let source = UsbFixture(usb, Rc::new(Cell::new(InventoryState::Ready)), None);
    let snapshot = inventory::capture(&source, super::super::registry::DEVICE_PROFILES).unwrap();
    assert!(snapshot["1-1"].automatic);
    assert!(snapshot["1-2"].automatic);
    for path in ["1-3", "1-4", "1-5", "1-6", "1-7", "1-8"] {
        assert!(!snapshot[path].automatic);
    }
}

#[test]
fn passive_candidate_classification_is_logged_without_attachment_details() {
    use variax_workbench::session_log::{SessionLog, Severity};
    let folder = tempfile::tempdir().unwrap();
    let (log, guard) = SessionLog::open(Some(folder.path().to_owned()), Severity::Trace);
    let trace = TraceOperation::with_log(&log, Endpoint::Workbench);
    let mut usb = SyntheticSysfs::new();
    usb.add_device("9-77", 0x0e41, 0x4152, "secret product", &[]);
    usb.add_device("9-78", 0x0e41, 0xffff, "secret product", &[]);
    usb.add_device("9-79", 0x0e41, 0x414a, "POD X3", &[]);
    usb.add_device("9-80", 0x0e41, 0x414b, "POD X3 Live", &[]);
    usb.add_device("9-81", 0x0e41, 0x414c, "POD X3 Pro", &[]);
    let mut service = DetectionService::new(Box::new(UsbFixture(
        usb,
        Rc::new(Cell::new(InventoryState::Ready)),
        None,
    )));
    service.set_trace_root(&trace);
    service
        .refresh_at(
            Scan::Automatic,
            super::super::registry::DEVICE_PROFILES,
            Instant::now(),
        )
        .unwrap();
    assert!(
        service
            .attachments
            .values()
            .all(|attachment| attachment.bridge.is_none())
    );
    drop(guard);
    let text = std::fs::read_to_string(log.status().path.unwrap()).unwrap();
    assert!(text.contains("line6_ambiguous"));
    assert!(text.contains("line6_unknown"));
    assert_eq!(text.matches("line6_supported_pending_route").count(), 2);
    assert!(!text.contains("9-77"));
    assert!(!text.contains("secret product"));
}

impl PresenceSource for UsbFixture {
    fn metadata(&self) -> &dyn OsMetadataSource {
        &self.0
    }

    fn usb_devices(&self) -> Result<Vec<UsbDevice>, MetadataError> {
        if self.1.get() == InventoryState::RegistryFailure {
            return Err(MetadataError::Unreadable(
                "the USB device list from macOS".into(),
            ));
        }
        if self.1.get() == InventoryState::Detached {
            return Ok(Vec::new());
        }
        self.0.usb_devices()
    }

    fn usb_open_candidate(&self, _: &str) -> bool {
        self.1.get() == InventoryState::Ready
    }

    fn usb_address(&self, _: &str) -> Option<u8> {
        Some(10)
    }

    fn usb_registry_id(&self, _: &str) -> Option<u64> {
        self.2
    }
}

#[test]
fn cadence_does_not_overlap_an_active_worker_and_quit_waits_for_its_release() {
    let (cancelled, observe_cancelled) = mpsc::channel();
    let (release, allow_release) = mpsc::channel();
    let allow_release = std::sync::Mutex::new(allow_release);
    let wait_for_quit = move |_: &Job, cancel: &AtomicBool| {
        while !cancel.load(Ordering::Relaxed) {
            std::thread::yield_now();
        }
        cancelled.send(()).unwrap();
        allow_release.lock().unwrap().recv().unwrap();
        Outcome::Finished {
            pod_firmware: None,
            guitar: Guitar::Unavailable("Identification cancelled.".into()),
        }
    };

    let mut usb = SyntheticSysfs::new();
    usb.add_device("1-1", 0x0e41, 0x4650, "PODxt Live", &[]);
    let mut service = DetectionService::new(Box::new(UsbFixture(
        usb,
        Rc::new(Cell::new(InventoryState::Ready)),
        Some(30),
    )));
    service.identify = Some(Arc::new(move |job, stop, _, _| wait_for_quit(job, stop)));
    let start = Instant::now();
    let profiles = super::super::registry::DEVICE_PROFILES;
    service
        .refresh_at(Scan::Automatic, profiles, start)
        .unwrap();
    for poll in 1..=20 {
        service
            .refresh_at(
                Scan::Automatic,
                profiles,
                start + MAC_DISCOVERY_INTERVAL * poll,
            )
            .unwrap();
        assert_eq!(service.worker.as_ref().unwrap().job.kind, JobKind::Initial);
        assert_eq!(
            service.next_mac_identity,
            Some(start + MAC_DISCOVERY_INTERVAL)
        );
    }

    assert!(service.cancel_for_quit());
    observe_cancelled
        .recv_timeout(Duration::from_secs(5))
        .expect("identity worker did not observe quit");
    assert!(service.cancel_for_quit());
    release.send(()).unwrap();
    await_worker(&service);
    assert!(!service.cancel_for_quit());
    service
        .refresh_at(
            Scan::Automatic,
            profiles,
            start + MAC_DISCOVERY_INTERVAL * 21,
        )
        .unwrap();
    assert!(service.worker.is_none());
    assert!(
        !service.attachments["1-1"]
            .bridge
            .as_ref()
            .unwrap()
            .pending()
    );
}

#[cfg(feature = "usb")]
#[test]
fn refused_mac_pair_keeps_diagnostic_and_runs_standalone_identity() {
    let mut usb = SyntheticSysfs::new();
    usb.add_device("1-1", 0x0e41, 0x4650, "PODxt Live", &[]);
    let mut service = DetectionService::new(Box::new(UsbFixture(
        usb,
        Rc::new(Cell::new(InventoryState::Ready)),
        Some(30),
    )));
    let start = Instant::now();
    let profiles = super::super::registry::DEVICE_PROFILES;
    service
        .refresh_at(Scan::Confirmed, profiles, start)
        .unwrap();
    let key = service.attachment_key("1-1");
    service.apply_outcome(
        Job {
            attachment: key.clone(),
            kind: JobKind::Initial,
        },
        Outcome::Finished {
            pod_firmware: Some("3.01"),
            guitar: Guitar::Silent,
        },
        start,
    );

    let refusal = "PODxt USB interface 0: claim refused by macOS.";
    service.worker = Some(
        Worker::start(
            Job {
                attachment: key.clone(),
                kind: JobKind::Listen,
            },
            move |_, _| Outcome::MacListenerUnavailable(refusal.into()),
        )
        .unwrap(),
    );
    let deadline = Instant::now() + Duration::from_secs(2);
    while !service.worker.as_ref().unwrap().finished() {
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    }
    service.finish_worker(start);
    let bridge = service.bridge_mut(&key).unwrap();
    assert_eq!(bridge.mac_pairing_error.as_deref(), Some(refusal));
    assert_eq!(bridge.queued, Some(JobKind::DiscoverGuitar));
    assert!(!bridge.suspended);

    service.identify = Some(Arc::new(|job, _, _, _| {
        assert_eq!(job.kind, JobKind::DiscoverGuitar);
        Outcome::Finished {
            pod_firmware: None,
            guitar: Guitar::Verified("3.10"),
        }
    }));
    let retry = start + Duration::from_secs(1);
    service.start_queued(retry);
    while !service.worker.as_ref().unwrap().finished() {
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    }
    let devices = service
        .refresh_at(Scan::Confirmed, profiles, retry)
        .unwrap();
    let pod = devices
        .iter()
        .find(|device| device.key.family_id == "podxt")
        .unwrap();
    assert!(pod.guitar_status.as_deref().unwrap().contains(refusal));
    assert!(pod.variax_companion.is_none());
    assert!(
        devices
            .iter()
            .any(|device| device.support == DeviceSupport::Verified("3.10"))
    );
    service.start_queued(retry + Duration::from_secs(1));
    assert!(service.worker.is_none());
}

#[test]
fn revoked_mac_discovery_resumes_at_the_interrupted_stage_after_release() {
    let mut recovered = Vec::new();
    for interrupted in [
        InventoryState::RegistryFailure,
        InventoryState::InterfacesUnavailable,
    ] {
        for kind in [JobKind::Initial, JobKind::DiscoverGuitar] {
            recovered.push(check_revoked(
                interrupted,
                kind,
                Outcome::MacCancelled { pod_firmware: None },
                false,
            ));
        }
    }
    assert_eq!(
        recovered,
        [Some(JobKind::Initial), Some(JobKind::DiscoverGuitar)].repeat(2)
    );
}

fn check_revoked(
    interrupted: InventoryState,
    kind: JobKind,
    outcome: Outcome,
    quit: bool,
) -> Option<JobKind> {
    let (mut service, state, job, start) = in_flight(kind);
    let later = start + Duration::from_secs(10);
    let profiles = super::super::registry::DEVICE_PROFILES;

    let (cancelled, observe_cancelled) = mpsc::channel();
    let (release, allow_release) = mpsc::channel();
    service.worker = Some(
        Worker::start(job.clone(), move |_, cancel| {
            while !cancel.load(Ordering::Relaxed) {
                std::thread::yield_now();
            }
            cancelled.send(()).unwrap();
            allow_release.recv_timeout(Duration::from_secs(5)).unwrap();
            outcome
        })
        .unwrap(),
    );

    state.set(interrupted);
    let result = service.refresh_at(Scan::Automatic, profiles, later);
    assert_eq!(
        result.is_err(),
        interrupted == InventoryState::RegistryFailure
    );
    observe_cancelled
        .recv_timeout(Duration::from_secs(5))
        .unwrap();
    state.set(InventoryState::Ready);
    service
        .refresh_at(Scan::Automatic, profiles, later)
        .unwrap();
    assert_eq!(service.worker.as_ref().unwrap().job, job);
    assert!(
        service
            .bridge_mut(&job.attachment)
            .unwrap()
            .queued
            .is_none()
    );

    if quit {
        assert!(service.cancel_for_quit());
    }
    release.send(()).unwrap();
    await_worker(&service);
    service
        .refresh_at(Scan::Automatic, profiles, later)
        .unwrap();
    assert!(service.worker.is_none());
    service.bridge_mut(&job.attachment).unwrap().queued
}

fn in_flight(kind: JobKind) -> (DetectionService, Rc<Cell<InventoryState>>, Job, Instant) {
    in_flight_with_registry(kind, Some(30))
}

#[test]
fn low_pod_identity_waits_without_retry_then_offers_retry_after_timeout() {
    let (mut service, _, job, now) = in_flight(JobKind::Initial);
    let profiles = super::super::registry::DEVICE_PROFILES;
    let mut bytes = variax_workbench::identity_stage::bridge_reply();
    bytes[12..16].copy_from_slice(&[0, 0, 0, 3]);
    let identity = line6_devices::identity::Identity::parse(&bytes).unwrap();
    let notice = FirmwareNotice::podxt(&identity).unwrap();
    assert!(notice.podxt_below_floor());
    let temp = tempfile::tempdir().unwrap();
    let (log, guard) = variax_workbench::session_log::SessionLog::open_lossless_for_test(
        Some(temp.path().into()),
        variax_workbench::session_log::Severity::Trace,
    );
    let trace = TraceOperation::with_log(&log, Endpoint::Podxt);
    diagnostics::result(&trace, &job, &Outcome::UnverifiedPod(notice), None);
    drop(guard);
    let text = std::fs::read_to_string(log.status().path.unwrap()).unwrap();
    let event: serde_json::Value = text
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .find(|row: &serde_json::Value| row["category"] == "podxt_early_identity")
        .unwrap();
    assert_eq!(event["family"], identity.family);
    assert_eq!(event["member"], identity.member);
    assert_eq!(event["major"], 0);
    assert_eq!(event["minor"], 3);
    service.apply_outcome(job.clone(), Outcome::UnverifiedPod(notice), now);
    service.rebuild_devices(Scan::Automatic, profiles);
    let pod = service
        .known
        .values()
        .find(|device| device.key.family_id == "podxt")
        .unwrap();
    assert_eq!(pod.support, DeviceSupport::IdentityPending);
    assert!(!pod.retry_podxt_identity);
    assert!(pod.pod_warning.is_none());
    let bridge = service.bridge_mut(&job.attachment).unwrap();
    assert!(!bridge.pending());
    bridge.pod_starting_since = Some(Instant::now() - Duration::from_secs(61));
    service.rebuild_devices(Scan::Automatic, profiles);
    let pod = service
        .known
        .values()
        .find(|device| device.key.family_id == "podxt")
        .unwrap();
    assert_eq!(pod.support, DeviceSupport::UsbOnly);
    assert!(pod.retry_podxt_identity);
    assert_eq!(
        pod.guitar_status.as_deref(),
        Some("PODxt Live is still starting.")
    );
}

fn in_flight_with_registry(
    kind: JobKind,
    registry_id: Option<u64>,
) -> (DetectionService, Rc<Cell<InventoryState>>, Job, Instant) {
    let mut usb = SyntheticSysfs::new();
    usb.add_device("1-1", 0x0e41, 0x4650, "PODxt Live", &[]);
    let state = Rc::new(Cell::new(InventoryState::Ready));
    let mut service = DetectionService::new(Box::new(UsbFixture(usb, state.clone(), registry_id)));
    let start = Instant::now();
    let profiles = super::super::registry::DEVICE_PROFILES;
    service
        .refresh_at(Scan::Confirmed, profiles, start)
        .unwrap();
    let attachment = service.attachments.get_mut("1-1").unwrap();
    let job = Job {
        attachment: attachment.key.clone(),
        kind,
    };
    attachment.identity_started = true;
    let bridge = attachment.bridge.as_mut().unwrap();
    bridge.queued = None;
    bridge.running = Some(kind);
    if matches!(
        kind,
        JobKind::DiscoverGuitar
            | JobKind::RefreshGuitar
            | JobKind::VerifyGuitarOnReturn
            | JobKind::PollLinuxGuitar
    ) {
        bridge.pod = Some("3.01");
    }

    (service, state, job, start)
}

#[cfg(feature = "usb")]
#[test]
fn mac_intermediate_readiness_rejects_stale_and_cancelled_observations() {
    use super::identity::StartupReport;
    for revoked in [false, true] {
        let (mut service, _, job, now) = in_flight(JobKind::Initial);
        let (sent, observed) = mpsc::channel();
        let (release, wait) = mpsc::channel();
        let trace = service.trace_identity(&job);
        service.worker = Some(
            Worker::start_traced(job.clone(), trace, move |_, _, _, _, publish| {
                publish.send(StartupReport::MacPodReady("3.01")).unwrap();
                sent.send(()).unwrap();
                wait.recv().unwrap();
                Outcome::Finished {
                    pod_firmware: Some("3.01"),
                    guitar: Guitar::Silent,
                }
            })
            .unwrap(),
        );
        observed.recv_timeout(Duration::from_secs(5)).unwrap();
        if revoked {
            service.worker.as_mut().unwrap().revoke_observation();
        } else {
            service.attachments.get_mut("1-1").unwrap().open_candidate = false;
        }
        assert!(!service.publish_startup_report(now));
        assert!(service.bridge_mut(&job.attachment).unwrap().pod.is_none());
        release.send(()).unwrap();
        await_worker(&service);
        service.finish_worker(now);
    }
}

#[cfg(feature = "usb")]
#[test]
fn short_replug_hint_withholds_old_proof_until_fresh_identity() {
    let (mut service, _, job, _) = in_flight(JobKind::PollLinuxGuitar);
    let bridge = service.bridge_mut(&job.attachment).unwrap();
    bridge.guitar = Some((42, GuitarIdentity::Verified("3.10")));
    bridge.last_notice = Some(Notice::Connected);
    bridge.running = None;
    let key = DeviceKey {
        attachment: job.attachment.clone(),
        family_id: "variax",
        linked_generation: Some(42),
    };
    bridge.companion.register(Some(key.clone()));
    assert!(bridge.companion.is_current(&key));
    bridge.observe_monitor_notice(Notice::Connected);
    assert!(bridge.guitar_verification_uncertain);
    assert!(!bridge.companion.is_current(&key));
    assert_eq!(bridge.queued, Some(JobKind::VerifyGuitarOnReturn));
}

#[cfg(feature = "usb")]
#[test]
fn mac_companion_two_silent_requests_disconnect_and_later_reverify() {
    let (mut service, _, job, now) = in_flight(JobKind::PollLinuxGuitar);
    let profiles = super::super::registry::DEVICE_PROFILES;
    let complete = |service: &mut DetectionService, guitar| {
        let (send, receive) = mpsc::channel();
        send.send(Outcome::Finished {
            pod_firmware: None,
            guitar,
        })
        .unwrap();
        let trace = service.trace_identity(&job);
        let bridge = service.bridge_mut(&job.attachment).unwrap();
        bridge.running = Some(job.kind);
        bridge.companion_identity = Some((job.clone(), trace, receive));
        service.collect_companion_identity(now);
        service.rebuild_devices(Scan::Automatic, profiles);
    };
    complete(&mut service, Guitar::Verified("3.10"));
    let old_key = service
        .known
        .keys()
        .find(|key| key.linked_generation.is_some())
        .unwrap()
        .clone();
    complete(&mut service, Guitar::Silent);
    assert!(!service.known.contains_key(&old_key));
    let bridge = service.bridge_mut(&job.attachment).unwrap();
    assert_eq!(bridge.pod, Some("3.01"));
    assert!(bridge.guitar.is_none());
    assert_eq!(bridge.last_notice, Some(Notice::Disconnected));
    assert_eq!(
        bridge.linux_guitar_watch.deadline(),
        Some(now + LINUX_GUITAR_ABSENT_INTERVAL)
    );
    complete(&mut service, Guitar::Verified("3.10"));
    assert!(
        service
            .known
            .values()
            .any(|device| device.key.linked_generation.is_some()
                && device.support == DeviceSupport::Verified("3.10"))
    );
}

fn await_worker(service: &DetectionService) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !service.worker.as_ref().unwrap().finished() {
        assert!(Instant::now() < deadline, "fake worker did not finish");
        std::thread::yield_now();
    }
}

#[test]
fn completed_mac_discovery_revoked_before_collection_rearms_without_publishing_proof() {
    for interrupted in [
        InventoryState::RegistryFailure,
        InventoryState::InterfacesUnavailable,
    ] {
        for (kind, outcome) in [
            (JobKind::Initial, Outcome::Deferred),
            (JobKind::Initial, Outcome::OtherProcessBusy),
            (JobKind::DiscoverGuitar, Outcome::Deferred),
            (JobKind::DiscoverGuitar, Outcome::OtherProcessBusy),
            (JobKind::Initial, Outcome::MacPodSilent),
            (
                JobKind::Initial,
                Outcome::MacCancelled {
                    pod_firmware: Some("3.01"),
                },
            ),
            (
                JobKind::Initial,
                Outcome::Finished {
                    pod_firmware: Some("3.01"),
                    guitar: Guitar::Silent,
                },
            ),
            (
                JobKind::Initial,
                Outcome::Finished {
                    pod_firmware: Some("3.01"),
                    guitar: Guitar::Verified("3.10"),
                },
            ),
            (
                JobKind::DiscoverGuitar,
                Outcome::Finished {
                    pod_firmware: None,
                    guitar: Guitar::Silent,
                },
            ),
            (
                JobKind::DiscoverGuitar,
                Outcome::Finished {
                    pod_firmware: None,
                    guitar: Guitar::Verified("3.10"),
                },
            ),
        ] {
            let (service, job, rearm_at) =
                completed_then_revoked(interrupted, kind, outcome, false);
            let bridge = service.attachments["1-1"].bridge.as_ref().unwrap();
            assert_eq!(bridge.queued, Some(kind));
            assert_eq!(bridge.pod.is_some(), kind == JobKind::DiscoverGuitar);
            assert!(bridge.guitar.is_none());
            assert_eq!(service.next_mac_identity, Some(rearm_at));
            assert_eq!(service.attachments["1-1"].key, job.attachment);
        }
    }
}

#[test]
fn revoked_mac_discovery_preserves_terminal_outcomes_and_quit() {
    use variax_workbench::{firmware_notice::FirmwareNotice, identity_stage::bridge_reply};
    let mut wrong_firmware = bridge_reply();
    wrong_firmware[15] = 2;
    let reply = line6_devices::identity::Identity::parse(&wrong_firmware).unwrap();
    for (outcome, suspended, warning) in [
        (
            Outcome::Finished {
                pod_firmware: Some("3.01"),
                guitar: Guitar::Unavailable("USB read failed.".into()),
            },
            false,
            false,
        ),
        (
            Outcome::UnverifiedPod(FirmwareNotice::podxt(&reply).unwrap()),
            false,
            true,
        ),
        (
            Outcome::Finished {
                pod_firmware: None,
                guitar: Guitar::CleanupFailed,
            },
            true,
            false,
        ),
    ] {
        let (service, _, _) = completed_then_revoked(
            InventoryState::InterfacesUnavailable,
            JobKind::Initial,
            outcome,
            false,
        );
        let bridge = service.attachments["1-1"].bridge.as_ref().unwrap();
        assert!(!bridge.pending());
        assert!(bridge.pod.is_none());
        assert_eq!(bridge.suspended, suspended);
        assert_eq!(bridge.pod_warning.is_some(), warning);
    }
    assert_eq!(
        check_revoked(
            InventoryState::RegistryFailure,
            JobKind::Initial,
            Outcome::MacCancelled { pod_firmware: None },
            true,
        ),
        None
    );
    assert_eq!(
        check_revoked(
            InventoryState::InterfacesUnavailable,
            JobKind::RefreshGuitar,
            Outcome::MacCancelled { pod_firmware: None },
            false,
        ),
        None
    );
    for outcome in [
        Outcome::MacPodSilent,
        Outcome::Deferred,
        Outcome::OtherProcessBusy,
    ] {
        let (service, _, _) = completed_then_revoked(
            InventoryState::RegistryFailure,
            JobKind::Initial,
            outcome,
            true,
        );
        assert!(
            !service.attachments["1-1"]
                .bridge
                .as_ref()
                .unwrap()
                .pending()
        );
    }
}

fn completed_then_revoked(
    interrupted: InventoryState,
    kind: JobKind,
    outcome: Outcome,
    quit: bool,
) -> (DetectionService, Job, Instant) {
    let (mut service, state, job, now) = in_flight(kind);
    service.worker = Some(Worker::start(job.clone(), move |_, _| outcome).unwrap());
    await_worker(&service);
    let profiles = super::super::registry::DEVICE_PROFILES;
    state.set(interrupted);
    let _ = service.refresh_at(Scan::Automatic, profiles, now);
    if interrupted == InventoryState::InterfacesUnavailable {
        assert!(service.worker.is_none());
        assert!(!service.attachments["1-1"].open_candidate);
    }
    if quit {
        assert!(!service.cancel_for_quit());
    }
    state.set(InventoryState::Ready);
    service.refresh_at(Scan::Automatic, profiles, now).unwrap();
    assert!(service.worker.is_none());
    (service, job, now + MAC_DISCOVERY_INTERVAL)
}

#[test]
fn quitting_discards_completed_silence_before_it_can_rearm() {
    let (mut service, _, job, now) = in_flight(JobKind::Initial);
    service.worker = Some(Worker::start(job, |_, _| Outcome::MacPodSilent).unwrap());
    await_worker(&service);
    assert!(!service.cancel_for_quit());
    let profiles = super::super::registry::DEVICE_PROFILES;
    service
        .refresh_at(Scan::Automatic, profiles, now + MAC_DISCOVERY_INTERVAL)
        .unwrap();
    assert!(
        !service.attachments["1-1"]
            .bridge
            .as_ref()
            .unwrap()
            .pending()
    );
}

#[test]
fn revoked_busy_discovery_waits_for_both_the_cadence_and_fresh_readiness() {
    let (mut service, state, job, now) = in_flight(JobKind::DiscoverGuitar);
    service.worker = Some(Worker::start(job.clone(), |_, _| Outcome::OtherProcessBusy).unwrap());
    await_worker(&service);
    let profiles = super::super::registry::DEVICE_PROFILES;
    state.set(InventoryState::InterfacesUnavailable);
    service.refresh_at(Scan::Automatic, profiles, now).unwrap();
    assert!(service.worker.is_none());

    service.identify = Some(Arc::new(|_, _, _, _| Outcome::Finished {
        pod_firmware: None,
        guitar: Guitar::Verified("3.10"),
    }));
    let due = now + MAC_DISCOVERY_INTERVAL;
    state.set(InventoryState::Ready);
    service
        .refresh_at(Scan::Automatic, profiles, due - Duration::from_millis(1))
        .unwrap();
    assert!(service.worker.is_none());

    state.set(InventoryState::InterfacesUnavailable);
    service.refresh_at(Scan::Automatic, profiles, due).unwrap();
    assert!(service.worker.is_none());

    state.set(InventoryState::Ready);
    service.refresh_at(Scan::Automatic, profiles, due).unwrap();
    assert_eq!(service.worker.as_ref().unwrap().job, job);
}

#[test]
fn linux_loss_revokes_in_flight_identity_and_return_waits_for_release() {
    for result in [
        Outcome::Finished {
            pod_firmware: None,
            guitar: Guitar::Verified("3.10"),
        },
        Outcome::OtherProcessBusy,
        Outcome::Finished {
            pod_firmware: None,
            guitar: Guitar::CleanupFailed,
        },
        Outcome::Finished {
            pod_firmware: None,
            guitar: Guitar::DriverUnbound("Driver was not restored.".into()),
        },
    ] {
        let cleanup_failed = matches!(
            result,
            Outcome::Finished {
                guitar: Guitar::CleanupFailed,
                ..
            }
        );
        let driver_unbound = matches!(
            result,
            Outcome::Finished {
                guitar: Guitar::DriverUnbound(_),
                ..
            }
        );
        let (mut service, _, job, now) =
            in_flight_with_registry(JobKind::VerifyGuitarOnReturn, None);
        let profiles = super::super::registry::DEVICE_PROFILES;
        let bridge = service.bridge_mut(&job.attachment).unwrap();
        bridge.guitar = Some((42, GuitarIdentity::Verified("3.10")));
        bridge.last_guitar = Some("3.10");
        service.rebuild_devices(Scan::Automatic, profiles);
        let old_guitar = service
            .known
            .keys()
            .find(|key| key.linked_generation == Some(42))
            .unwrap()
            .clone();
        let (finish, allow_finish) = mpsc::channel();
        service.worker = Some(
            Worker::start(job.clone(), move |_, _| {
                allow_finish.recv_timeout(Duration::from_secs(5)).unwrap();
                result
            })
            .unwrap(),
        );

        let devices = service
            .report_guitar_disconnect(&old_guitar, profiles)
            .unwrap();
        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0].key.attachment, job.attachment);
        assert_eq!(devices[0].support, DeviceSupport::Verified("3.01"));
        assert_eq!(
            devices[0].guitar_status.as_deref(),
            Some("Guitar: disconnected · last verified Variax 600 3.10")
        );
        assert!(!service.queue_guitar_refresh(&job.attachment, false));

        service.apply_linux_notices(
            &job.attachment,
            vec![Notice::Connected, Notice::Connected],
            None,
        );
        service.refresh_at(Scan::Automatic, profiles, now).unwrap();
        assert_eq!(service.worker.as_ref().unwrap().job, job);
        assert_eq!(service.known.len(), 1);

        finish.send(()).unwrap();
        await_worker(&service);
        let devices = service.refresh_at(Scan::Automatic, profiles, now).unwrap();
        assert_eq!(
            devices.len(),
            1,
            "old identity must never restore the guitar"
        );
        assert_eq!(devices[0].support, DeviceSupport::Verified("3.01"));
        let bridge = service.bridge_mut(&job.attachment).unwrap();
        assert_eq!(bridge.suspended, cleanup_failed);
        assert_eq!(bridge.driver_unbound, driver_unbound);
        assert_eq!(
            bridge.queued,
            (!cleanup_failed && !driver_unbound).then_some(JobKind::VerifyGuitarOnReturn),
            "keep exactly the return work unless release failed"
        );
    }
}

#[test]
fn linux_listener_loss_preserves_manual_dispatch_and_busy_retry() {
    for (reattach, kind) in [
        (false, JobKind::RefreshGuitar),
        (true, JobKind::ReattachGuitarDriver),
    ] {
        let (mut service, _, mut listener, now) =
            in_flight_with_registry(JobKind::RefreshGuitar, None);
        listener.kind = JobKind::Listen;
        let key = &listener.attachment;
        let bridge = service.bridge_mut(key).unwrap();
        bridge.running = None;
        bridge.driver_unbound = reattach;
        bridge.guitar = (!reattach).then_some((42, GuitarIdentity::Verified("3.10")));
        bridge.last_guitar = Some("3.10");

        let (release, allow_release) = mpsc::channel();
        service.worker = Some(
            Worker::start(listener.clone(), move |_, cancel| {
                allow_release.recv_timeout(Duration::from_secs(5)).unwrap();
                assert!(cancel.load(Ordering::Relaxed));
                Outcome::Notices(vec![Notice::Disconnected])
            })
            .unwrap(),
        );
        service.identify = Some(Arc::new(|_, _, _, _| Outcome::OtherProcessBusy));
        let profiles = super::super::registry::DEVICE_PROFILES;
        assert!(service.queue_guitar_refresh(key, reattach));
        service.refresh_at(Scan::Automatic, profiles, now).unwrap();
        assert_eq!(service.worker.as_ref().unwrap().job, listener);

        release.send(()).unwrap();
        await_worker(&service);
        let devices = service.refresh_at(Scan::Automatic, profiles, now).unwrap();
        assert_eq!(devices.len(), 1, "listener loss withdraws old guitar proof");
        assert_eq!(devices[0].support, DeviceSupport::Verified("3.01"));
        assert_eq!(
            service.worker.as_ref().unwrap().job,
            Job {
                attachment: key.clone(),
                kind,
            }
        );

        // A further loss revokes in-flight proof, even if the worker has
        // already finished but its outcome has yet to be collected.
        service.apply_linux_notices(key, vec![Notice::Connected, Notice::Disconnected], None);
        await_worker(&service);
        service.refresh_at(Scan::Automatic, profiles, now).unwrap();
        assert!(service.worker.is_none(), "a busy result defers dispatch");
        assert!(service.bridge_mut(key).unwrap().waiting_for_other_process);

        // Accept further notices while the busy retry is queued.
        service.apply_linux_notices(key, vec![Notice::Connected, Notice::Disconnected], None);
        assert!(service.bridge_mut(key).unwrap().waiting_for_other_process);
        service.identify = Some(Arc::new(|_, _, _, _| Outcome::Finished {
            pod_firmware: None,
            guitar: Guitar::Verified("3.10"),
        }));
        service.refresh_at(Scan::Automatic, profiles, now).unwrap();
        assert_eq!(service.worker.as_ref().unwrap().job.kind, kind);
        await_worker(&service);
        let devices = service.refresh_at(Scan::Confirmed, profiles, now).unwrap();
        assert_eq!(devices.len(), 2);
        assert!(devices.iter().any(|device| {
            device.key.linked_generation.is_some()
                && device.key.linked_generation != Some(42)
                && device.support == DeviceSupport::Verified("3.10")
        }));
        assert!(!service.bridge_mut(key).unwrap().pending());
    }
}

#[test]
fn linux_listener_drops_decoded_loss_after_presence_is_revoked() {
    let (mut service, state, mut job, now) = in_flight_with_registry(JobKind::RefreshGuitar, None);
    job.kind = JobKind::Listen;
    let bridge = service.bridge_mut(&job.attachment).unwrap();
    bridge.running = None;
    bridge.guitar = Some((42, GuitarIdentity::Verified("3.10")));
    service.worker = Some(
        Worker::start(job.clone(), |_, cancel| {
            while !cancel.load(Ordering::Relaxed) {
                std::thread::yield_now();
            }
            Outcome::Notices(vec![Notice::Disconnected])
        })
        .unwrap(),
    );

    let profiles = super::super::registry::DEVICE_PROFILES;
    state.set(InventoryState::RegistryFailure);
    assert!(service.refresh_at(Scan::Automatic, profiles, now).is_err());
    state.set(InventoryState::Ready);
    await_worker(&service);
    let devices = service.refresh_at(Scan::Automatic, profiles, now).unwrap();
    assert_eq!(devices.len(), 2);
    let bridge = service.bridge_mut(&job.attachment).unwrap();
    assert!(
        bridge.can_refresh(),
        "keep the passive path available for return"
    );
}

#[test]
fn linux_listener_disregards_results_from_a_stale_generation() {
    let (mut service, _, mut job, now) = in_flight_with_registry(JobKind::RefreshGuitar, None);
    let bridge = service.bridge_mut(&job.attachment).unwrap();
    bridge.running = None;
    bridge.guitar = Some((42, GuitarIdentity::Verified("3.10")));

    // The USB path and address can both be reused after a replug.
    job.attachment.generation -= 1;
    job.kind = JobKind::Listen;
    service.worker =
        Some(Worker::start(job, |_, _| Outcome::Notices(vec![Notice::Disconnected])).unwrap());
    await_worker(&service);
    let profiles = super::super::registry::DEVICE_PROFILES;
    let devices = service.refresh_at(Scan::Automatic, profiles, now).unwrap();
    assert_eq!(devices.len(), 2);
    assert!(devices.iter().any(|device| {
        device.key.linked_generation == Some(42)
            && device.support == DeviceSupport::Verified("3.10")
    }));
}

#[cfg(feature = "usb")]
#[test]
fn save_evidence_does_not_cross_disconnect_with_reused_usb_coordinates() {
    let (mut service, _, job, _) = in_flight_with_registry(JobKind::RefreshGuitar, None);
    let old = Arc::clone(&service.attachments["1-1"].podxt_saves);
    let listener = old.begin();
    let slot = line6_devices::family::podxt::Location::tone_from_label("32D").unwrap();
    listener.observe(slot);
    let revision = old.revision();

    let profiles = super::super::registry::DEVICE_PROFILES;
    let state = Rc::new(Cell::new(InventoryState::Ready));
    let absent = UsbFixture(SyntheticSysfs::new(), Rc::clone(&state), None);
    service.refresh_attachments(inventory::capture(&absent, profiles).unwrap(), None);
    assert!(!listener.is_current());
    assert!(old.revision() > revision);
    let after_removal = old.revision();

    let mut usb = SyntheticSysfs::new();
    usb.add_device("1-1", 0x0e41, 0x4650, "PODxt Live", &[]);
    let present = UsbFixture(usb, state, None);
    service.refresh_attachments(inventory::capture(&present, profiles).unwrap(), None);
    let replacement = &service.attachments["1-1"];
    assert_eq!(
        replacement.key.usb_location(),
        job.attachment.usb_location()
    );
    assert_ne!(replacement.key, job.attachment);
    listener.observe(slot);
    assert_eq!(old.revision(), after_removal);
    assert_eq!(replacement.podxt_saves.revision(), 0);
    assert!(!replacement.podxt_saves.saved_since(0));
}

#[cfg(feature = "usb")]
#[test]
fn linux_program_notices_follow_the_verified_attachment_and_do_not_change_guitar_presence() {
    let (mut service, _, job, now) = in_flight_with_registry(JobKind::RefreshGuitar, None);
    let profiles = super::super::registry::DEVICE_PROFILES;
    let bridge = service.bridge_mut(&job.attachment).unwrap();
    bridge.guitar = Some((42, GuitarIdentity::Verified("3.10")));
    bridge.last_notice = Some(Notice::Connected);

    let program = PodxtProgram {
        channel: 127,
        observed_at: now,
    };
    let mut stale = job.attachment.clone();
    stale.generation += 1;
    service.apply_linux_notices(&stale, vec![Notice::PodxtProgram(program)], None);
    service.rebuild_devices(Scan::Automatic, profiles);
    assert!(
        service
            .known
            .values()
            .all(|device| device.podxt_program.is_none())
    );

    service.apply_linux_notices(
        &job.attachment,
        vec![
            Notice::PodxtProgram(program),
            Notice::PodxtProgram(PodxtProgram {
                channel: 1,
                observed_at: now - Duration::from_millis(1),
            }),
        ],
        None,
    );
    service.rebuild_devices(Scan::Automatic, profiles);
    let pod = service
        .known
        .values()
        .find(|item| item.key.family_id == "podxt")
        .unwrap();
    assert_eq!(pod.podxt_program, Some(program));
    let guitar = service
        .known
        .values()
        .find(|item| item.key.linked_generation == Some(42))
        .unwrap();
    assert_eq!(guitar.podxt_program, None);
    assert_eq!(
        service.bridge_mut(&job.attachment).unwrap().last_notice,
        Some(Notice::Connected)
    );
}

#[cfg(all(feature = "usb", target_os = "linux"))]
#[test]
fn linux_linked_follow_inputs_share_one_exclusive_rig_lease() {
    use line6_devices::{
        device_lock::{FollowDeviceLock, LockError},
        family::variax::{FollowUpdate, Preset, follow},
        gate::{GatePolicy, Operation},
        session::{Link, Path, Quiet, Session},
    };
    use variax_workbench::identity_stage::guitar_reply;

    // Use the production lock API against a private runtime directory. A
    // subprocess keeps the environment separate from parallel test workers
    // and from any owner's local rig lock.
    const CHILD: &str = "VARIAX_TEST_LINKED_FOLLOW_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let runtime = tempfile::tempdir().unwrap();
        let (_, module) = module_path!().split_once("::").unwrap();
        let exact = format!("{module}::linux_linked_follow_inputs_share_one_exclusive_rig_lease");
        let executable = std::env::args_os().next().unwrap();
        let output = std::process::Command::new(executable)
            .args(["--exact", &exact])
            .env(CHILD, runtime.path())
            .env("XDG_RUNTIME_DIR", runtime.path())
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("1 passed"),
            "{stdout}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }
    assert_eq!(std::env::var_os(CHILD), std::env::var_os("XDG_RUNTIME_DIR"));

    struct GuitarInput(std::collections::VecDeque<Vec<u8>>);
    impl Link for GuitarInput {
        fn path(&self) -> Path {
            Path::VariaxViaPodxt
        }
        fn write(&mut self, _: &[u8]) -> Result<(), String> {
            Ok(())
        }
        fn read(&mut self, _: Duration) -> Result<Option<Vec<u8>>, String> {
            self.0
                .pop_front()
                .map(Some)
                .ok_or("Fake guitar input exhausted".into())
        }
        fn elapsed(&self) -> Duration {
            Duration::ZERO
        }
        fn pause(&mut self, _: Duration) {}
    }

    struct ReadOnly;
    impl GatePolicy for ReadOnly {
        fn allows(&self, op: Operation) -> bool {
            matches!(op, Operation::VariaxIdentity | Operation::VariaxRead)
        }
    }

    fn podxt_input(job: &Job, cancel: &AtomicBool) -> Outcome {
        assert_eq!(job.kind, JobKind::Listen);
        let Ok(lease) = FollowDeviceLock::acquire_passive() else {
            return Outcome::Notices(Vec::new());
        };
        Outcome::Notices(notice::read_notices(
            |_| {
                assert!(matches!(FollowDeviceLock::acquire(), Err(LockError::Busy)));
                Ok(Some(vec![0xc0, 127]))
            },
            || cancel.load(Ordering::Relaxed) || lease.yield_requested(),
            |_| unreachable!("valid PODxt program change"),
            None,
        ))
    }

    let (mut service, _, mut job, now) = in_flight_with_registry(JobKind::RefreshGuitar, None);
    let bridge = service.bridge_mut(&job.attachment).unwrap();
    bridge.running = None;
    bridge.guitar = Some((42, GuitarIdentity::Verified("3.10")));
    job.kind = JobKind::Listen;
    let profiles = super::super::registry::DEVICE_PROFILES;
    let mut listen_for_podxt = || {
        service.worker = Some(Worker::start(job.clone(), podxt_input).unwrap());
        await_worker(&service);
        let devices = service.refresh_at(Scan::Automatic, profiles, now).unwrap();
        let pod = devices
            .iter()
            .find(|item| item.key.family_id == "podxt")
            .unwrap();
        let guitar = devices
            .iter()
            .find(|item| item.key.family_id == "variax")
            .unwrap();
        assert_eq!(pod.support, DeviceSupport::Verified("3.01"));
        assert_eq!(guitar.support, DeviceSupport::Verified("3.10"));
        assert_eq!(guitar.key.linked_generation, Some(42));
        assert_eq!(guitar.key.attachment, pod.key.attachment);
        assert!(guitar.podxt_program.is_none());
        pod.podxt_program.map(|program| program.channel)
    };

    let guitar_lease = FollowDeviceLock::acquire().unwrap();
    let mut quiet = Quiet;
    let input = GuitarInput(
        [
            guitar_reply(),
            vec![0xc0, 77],
            vec![0xb0, 7, 63],
            vec![0xb0, 79, 96],
        ]
        .into(),
    );
    let mut session = Session::new(input, &ReadOnly, &mut quiet);
    let updates = std::cell::RefCell::new(Vec::new());
    follow(
        guitar_lease.rig(),
        &mut session,
        || updates.borrow().len() == 3,
        |update| {
            if matches!(update, FollowUpdate::ProgramChange(_)) {
                // A PODxt movement on interface 0 cannot reach its decoder
                // while the active guitar session owns the sole rig lease.
                assert_eq!(listen_for_podxt(), None);
                assert!(!guitar_lease.yield_requested());
            }
            updates.borrow_mut().push(update);
        },
    )
    .unwrap();
    assert_eq!(
        updates.into_inner(),
        [
            FollowUpdate::ProgramChange(Preset::new(4, 2).unwrap()),
            FollowUpdate::Volume(63),
            FollowUpdate::TonePosition(96),
        ]
    );
    drop(guitar_lease);

    // A fresh physical movement can reach the same verified PODxt when
    // passive input owns the rig, even if Follow tries to acquire it.
    assert_eq!(listen_for_podxt(), Some(127));
}

#[test]
fn revoked_linux_poll_discards_proof_and_latches_an_unchecked_release() {
    let profiles = super::super::registry::DEVICE_PROFILES;
    for cleanup_failed in [false, true] {
        let (mut service, state, job, now) =
            in_flight_with_registry(JobKind::PollLinuxGuitar, None);
        service
            .bridge_mut(&job.attachment)
            .unwrap()
            .linux_guitar_watch
            .schedule(Some(now));
        let key = job.attachment.clone();
        service.worker = Some(
            Worker::start(job, move |_, _| Outcome::Finished {
                pod_firmware: None,
                guitar: if cleanup_failed {
                    Guitar::CleanupFailed
                } else {
                    Guitar::Verified("3.10")
                },
            })
            .unwrap(),
        );
        await_worker(&service);
        state.set(InventoryState::InterfacesUnavailable);
        service.refresh_at(Scan::Automatic, profiles, now).unwrap();
        let bridge = service.bridge_mut(&key).unwrap();
        assert!(bridge.guitar.is_none());
        assert_eq!(bridge.suspended, cleanup_failed);
        assert_eq!(
            bridge.linux_guitar_watch.deadline(),
            (!cleanup_failed).then_some(now + LINUX_GUITAR_ABSENT_INTERVAL)
        );
        assert!(service.worker.is_none());
    }
}

#[test]
fn failed_podxt_release_keeps_the_worker_route_and_suspends_detection() {
    use variax_workbench::session_log::{SessionLog, Severity};

    let folder = tempfile::tempdir().unwrap();
    let (log, guard) = SessionLog::open(Some(folder.path().to_owned()), Severity::Trace);
    let trace = TraceOperation::with_log(&log, Endpoint::Workbench);

    for (kind, registry_id, outcome) in [
        (JobKind::Initial, None, Outcome::PodIdentityReleaseFailed),
        (
            JobKind::Initial,
            Some(30),
            Outcome::PodIdentityReleaseFailed,
        ),
        (JobKind::Listen, Some(30), Outcome::ListenerCleanupFailed),
    ] {
        let (mut service, _, job, now) = in_flight_with_registry(kind, registry_id);
        service.set_trace_root(&trace);
        let worker_trace = service.trace_identity(&job);
        service.worker = Some(
            Worker::start_traced(job.clone(), worker_trace, move |_, _, _, _, _| outcome).unwrap(),
        );
        await_worker(&service);
        service.finish_worker(now);
        let bridge = service.bridge_mut(&job.attachment).unwrap();
        assert!(bridge.suspended);
        assert!(bridge.pod.is_none());
        assert!(bridge.queued.is_none());
    }

    drop(guard);
    let text = std::fs::read_to_string(log.status().path.unwrap()).unwrap();
    let records: Vec<serde_json::Value> = text
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .filter(|event: &serde_json::Value| event["outcome"] == "cleanup_failed")
        .collect();
    assert_eq!(records.len(), 3, "{text}");
    for (event, route) in records.iter().zip([
        "linux_podxt_raw_midi",
        "mac_usb_interrupt",
        "mac_podxt_interrupt",
    ]) {
        assert_eq!(event["route"], route);
        assert_eq!(event["endpoint"], "podxt");
        assert_eq!(event["reason"], "cleanup_failed");
    }
    assert!(!text.contains("1-1"));
}

#[test]
fn physical_usb_removal_rejects_stale_snapshots_and_passive_fallback_recovers() {
    use variax_workbench::attachment_key::PhysicalUsbIdentity;

    let profiles = super::super::registry::DEVICE_PROFILES;
    let (mut service, state, job, now) = in_flight_with_registry(JobKind::Initial, None);
    let wrong_address = PhysicalUsbIdentity::Path {
        path: job.attachment.path.clone(),
        address: Some(99),
    };
    assert!(
        service
            .physical_usb_removed(&wrong_address, profiles)
            .is_none()
    );
    let identity = PhysicalUsbIdentity::Path {
        path: job.attachment.path.clone(),
        address: job.attachment.address,
    };

    assert!(
        service
            .physical_usb_removed(&identity, profiles)
            .unwrap()
            .is_empty()
    );
    assert!(
        service
            .refresh_at(Scan::Automatic, profiles, now)
            .unwrap()
            .is_empty()
    );
    assert!(
        service.attachments.is_empty(),
        "stale inventory must not resurrect the route"
    );
    state.set(InventoryState::Detached);
    service.refresh_at(Scan::Automatic, profiles, now).unwrap();
    state.set(InventoryState::Ready);
    service.refresh_at(Scan::Automatic, profiles, now).unwrap();
    assert_ne!(
        service.attachment_key(&job.attachment.path).generation,
        job.attachment.generation
    );
    assert!(service.attachments.contains_key(&job.attachment.path));
}

#[test]
fn retired_usb_identity_reports_observed_detach_without_cleanup_error() {
    use variax_workbench::session_log::{SessionLog, Severity};

    let folder = tempfile::tempdir().unwrap();
    let (log, guard) = SessionLog::open(Some(folder.path().to_owned()), Severity::Trace);
    let trace = TraceOperation::with_log(&log, Endpoint::Workbench);
    let profiles = super::super::registry::DEVICE_PROFILES;

    for registry in [None, Some(30)] {
        let (mut service, state, job, now) = in_flight_with_registry(JobKind::Listen, registry);
        service.set_trace_root(&trace);
        let worker_trace = service.trace_identity(&job);
        service.worker = Some(
            Worker::start_traced(job, worker_trace, |_, _, _, _, _| {
                Outcome::ListenerCleanupFailed
            })
            .unwrap(),
        );
        await_worker(&service);
        state.set(InventoryState::Detached);
        assert!(
            service
                .refresh_at(Scan::Automatic, profiles, now)
                .unwrap()
                .is_empty()
        );
    }

    drop(guard);
    let text = std::fs::read_to_string(log.status().path.unwrap()).unwrap();
    let records: Vec<serde_json::Value> = text
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(
        records
            .iter()
            .filter(|event| event["stage"] == "verification" && event["outcome"] == "detached")
            .count(),
        2,
        "{text}"
    );
    assert!(
        !records
            .iter()
            .any(|event| event["outcome"] == "cleanup_failed"),
        "{text}"
    );
}

#[test]
fn failed_linux_listener_release_disables_the_identity_fallback() {
    let (mut service, _, mut job, now) = in_flight_with_registry(JobKind::PollLinuxGuitar, None);
    let bridge = service.bridge_mut(&job.attachment).unwrap();
    bridge.running = None;
    bridge.linux_guitar_watch.schedule(Some(now));
    job.kind = JobKind::Listen;
    service.worker =
        Some(Worker::start(job.clone(), |_, _| Outcome::ListenerCleanupFailed).unwrap());
    await_worker(&service);
    service
        .refresh_at(
            Scan::Automatic,
            super::super::registry::DEVICE_PROFILES,
            now,
        )
        .unwrap();
    let bridge = service.bridge_mut(&job.attachment).unwrap();
    assert!(bridge.suspended);
    assert!(bridge.linux_guitar_watch.deadline().is_none());
    assert!(bridge.guitar.is_none());
    assert!(!service.queue_guitar_refresh(&job.attachment, false));
}

#[test]
fn ordered_linux_watcher_rearms_after_the_frame_collects_a_checked_probe() {
    let (mut service, _, job, now) = in_flight_with_registry(JobKind::PollLinuxGuitar, None);
    let bridge = service.bridge_mut(&job.attachment).unwrap();
    bridge.running = None;
    let watch = Arc::clone(&bridge.linux_guitar_watch);
    watch.schedule(Some(now + LINUX_GUITAR_ABSENT_INTERVAL));
    assert!(
        !watch
            .poll(now, || panic!("the watcher deadline is in the future"))
            .unwrap()
    );

    let due = now + LINUX_GUITAR_ABSENT_INTERVAL;
    assert!(
        watch
            .poll(due, || Outcome::Finished {
                pod_firmware: None,
                guitar: Guitar::Verified("3.10"),
            })
            .unwrap()
    );
    assert!(
        !watch
            .poll(due, || panic!("the frame must collect the first result"))
            .unwrap()
    );

    let devices = service
        .refresh_at(
            Scan::Automatic,
            super::super::registry::DEVICE_PROFILES,
            due,
        )
        .unwrap();
    let guitar = devices
        .iter()
        .find(|device| device.key.family_id == "variax")
        .unwrap();
    assert_eq!(guitar.support, DeviceSupport::Verified("3.10"));
    assert_eq!(guitar.key.attachment, job.attachment);
    assert_eq!(watch.deadline(), Some(due + LINUX_GUITAR_PRESENT_INTERVAL));
}

#[test]
fn ordered_linux_watcher_drops_revoked_proof_and_reports_unchecked_cleanup() {
    for cleanup_failed in [false, true] {
        let (mut service, _, job, now) = in_flight_with_registry(JobKind::PollLinuxGuitar, None);
        let bridge = service.bridge_mut(&job.attachment).unwrap();
        bridge.running = None;
        let watch = Arc::clone(&bridge.linux_guitar_watch);
        watch.schedule(Some(now));

        assert!(
            watch
                .poll(now, || {
                    watch.invalidate();
                    Outcome::Finished {
                        pod_firmware: None,
                        guitar: if cleanup_failed {
                            Guitar::CleanupFailed
                        } else {
                            Guitar::Verified("3.10")
                        },
                    }
                })
                .is_err()
        );
        service.collect_linux_guitar_watch(now);
        let bridge = service.bridge_mut(&job.attachment).unwrap();
        assert!(bridge.guitar.is_none());
        assert_eq!(bridge.suspended, cleanup_failed);
        assert_eq!(watch.deadline(), (!cleanup_failed).then_some(now));
    }
}

#[test]
fn verified_scan_and_notice_keep_the_immediate_operation_across_scheduling() {
    use variax_workbench::session_log::{SessionLog, Severity};

    let folder = tempfile::tempdir().unwrap();
    let (log, guard) =
        SessionLog::open_lossless_for_test(Some(folder.path().into()), Severity::Trace);
    let profiles = super::super::registry::DEVICE_PROFILES;
    let mut inventory = InventoryRefresh::default();
    inventory.startup(Some(&log));
    let mut usb = SyntheticSysfs::new();
    usb.add_device("1-1", 0x0e41, 0x4650, "PODxt Live", &[]);
    let mut detector = DetectionService::new(Box::new(UsbFixture(
        usb,
        Rc::new(Cell::new(InventoryState::Ready)),
        None,
    )));
    detector.identify = Some(Arc::new(|job, _, _, _| Outcome::Finished {
        pod_firmware: (job.kind == JobKind::Initial).then_some("3.01"),
        guitar: Guitar::Verified("3.10"),
    }));
    inventory.request(Scan::Confirmed);
    assert!(matches!(
        inventory.poll(&mut detector, profiles),
        Some((Scan::Confirmed, Ok(_)))
    ));
    assert!(detector.worker.is_none());
    let now = Instant::now();
    detector.start_queued(now);
    await_worker(&detector);
    detector.finish_worker(now);
    let key = detector.attachments["1-1"].key.clone();
    let listener = detector.trace_operation(Endpoint::Podxt);
    detector.apply_linux_notices(
        &key,
        vec![Notice::Disconnected, Notice::Connected],
        Some(&listener),
    );
    detector.start_queued(now);
    assert_eq!(
        detector.worker.as_ref().unwrap().job.kind,
        JobKind::VerifyGuitarOnReturn
    );
    await_worker(&detector);
    detector.finish_worker(now);
    detector.identify = Some(Arc::new(|_, _, _, _| Outcome::Finished {
        pod_firmware: None,
        guitar: Guitar::Silent,
    }));
    let bridge = detector.bridge_mut(&key).unwrap();
    bridge.mark_guitar_uncertain();
    bridge.linux_guitar_watch.schedule(Some(now));
    detector.start_queued(now);
    assert_eq!(
        detector.worker.as_ref().unwrap().job.kind,
        JobKind::PollLinuxGuitar
    );
    await_worker(&detector);
    detector.finish_worker(now);
    drop(guard);

    let text = std::fs::read_to_string(log.status().path.unwrap()).unwrap();
    let rows: Vec<serde_json::Value> = text
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let scan = rows
        .iter()
        .find(|row| row["reason"] == "confirmed_scan")
        .unwrap();
    let notice = rows
        .iter()
        .find(|row| row["reason"] == "passive_notice" && row["outcome"] == "observed")
        .unwrap();
    assert!(
        rows.iter().any(|row| {
            row["parent_operation"] == scan["operation"]
                && row["stage"] == "verification"
                && row["outcome"] == "started"
        }),
        "{text}",
    );
    let caused = rows
        .iter()
        .find(|row| row["caused_by"] == notice["operation"] && row["stage"] == "verification")
        .unwrap();
    assert!(
        rows.iter().any(|row| {
            row["operation"] == caused["operation"]
                && row["stage"] == "verification"
                && row["outcome"] == "verified"
        }),
        "{text}",
    );
    for reason in ["timed_check", "rearmed"] {
        assert!(rows.iter().any(|row| row["reason"] == reason), "{text}");
    }
    assert!(!text.contains(r#""1-1""#));
}

#[test]
fn standalone_attachment_offers_variax_after_identity_and_withdraws_on_vdi_disconnect() {
    let mut usb = SyntheticSysfs::new();
    usb.add_device("1-1", 0x0e41, 0x534d, "Variax USB Interface", &[]);
    for registry in [None, Some(900)] {
        let mut service = DetectionService::new(Box::new(UsbFixture(
            usb.clone(),
            Rc::new(Cell::new(InventoryState::Ready)),
            registry,
        )));
        let now = Instant::now();
        let profiles = super::super::registry::DEVICE_PROFILES;
        let devices = service.refresh_at(Scan::Automatic, profiles, now).unwrap();
        let [bridge] = devices.as_slice() else {
            panic!("expected one USB bridge")
        };
        assert_eq!(bridge.support, DeviceSupport::IdentityPending);
        assert!(bridge.key.attachment.standalone_variax);
        assert!(service.paired_relay().is_none());

        let outcome = |guitar| Outcome::Finished {
            pod_firmware: None,
            guitar,
        };
        let key = bridge.key.attachment.clone();
        service.apply_outcome(
            Job {
                attachment: key.clone(),
                kind: JobKind::Initial,
            },
            outcome(Guitar::Verified("3.10")),
            now,
        );
        service.rebuild_devices(Scan::Automatic, profiles);
        let guitar = service.known.values().next().unwrap();
        assert_eq!(guitar.support, DeviceSupport::Verified("3.10"));
        assert_eq!(guitar.key.family_id, "variax");
        assert!(guitar.key.podxt_upstream().is_none());
        let guitar = guitar.key.clone();

        let result = service.report_guitar_disconnect(&guitar, profiles).unwrap();
        assert_eq!(result.len(), 1);
        assert_ne!(result[0].key, guitar);
        assert!(!matches!(result[0].support, DeviceSupport::Verified(_)));
    }
}

#[cfg(all(feature = "usb", target_os = "linux"))]
mod launch_recovery {
    use super::*;
    use line6_devices::transport::usb::VariaxDriverBinding::{Expected, Unbound};

    struct LaunchInventory {
        relay: SyntheticSysfs,
        unrelated: SyntheticSysfs,
        state: Rc<Cell<Observation>>,
    }

    #[derive(Clone, Copy)]
    enum Observation {
        Unreadable,
        Empty,
        Relay { address: u8, ready: bool },
        Unrelated,
    }

    impl PresenceSource for LaunchInventory {
        fn metadata(&self) -> &dyn OsMetadataSource {
            &self.relay
        }

        fn usb_devices(&self) -> Result<Vec<UsbDevice>, MetadataError> {
            match self.state.get() {
                Observation::Unreadable => Err(MetadataError::Unreadable("test inventory".into())),
                Observation::Empty => Ok(Vec::new()),
                Observation::Relay { .. } => self.relay.usb_devices(),
                Observation::Unrelated => self.unrelated.usb_devices(),
            }
        }

        fn usb_address(&self, _: &str) -> Option<u8> {
            match self.state.get() {
                Observation::Relay { address, .. } => Some(address),
                _ => None,
            }
        }

        fn usb_open_candidate(&self, _: &str) -> bool {
            matches!(self.state.get(), Observation::Relay { ready: true, .. })
        }
    }

    fn service(state: Observation) -> (DetectionService, Rc<Cell<Observation>>) {
        let state = Rc::new(Cell::new(state));
        let mut relay = SyntheticSysfs::new();
        relay.add_device("1-1", 0x0e41, 0x4650, "PODxt Live", &[]);
        let mut unrelated = SyntheticSysfs::new();
        unrelated.add_device("1-1", 0xcafe, 1, "Unrelated", &[]);
        let service = DetectionService::new(Box::new(LaunchInventory {
            relay,
            unrelated,
            state: state.clone(),
        }));
        (service, state)
    }

    fn scan(service: &mut DetectionService) -> Result<Vec<DetectedDevice>, MetadataError> {
        service.refresh_at(
            Scan::Automatic,
            super::super::super::registry::DEVICE_PROFILES,
            Instant::now(),
        )
    }

    fn initial_job(service: &DetectionService) -> Job {
        let entry = &service.attachments["1-1"];
        assert_eq!(
            entry.bridge.as_ref().unwrap().queued,
            Some(JobKind::Initial)
        );
        Job {
            attachment: entry.key.clone(),
            kind: JobKind::Initial,
        }
    }

    fn identify(
        job: &Job,
        permission: Option<&AtomicBool>,
        bound: bool,
        recover: impl FnOnce() -> Result<(), String>,
    ) -> Guitar {
        identity::with_guitar_driver(
            job.kind,
            permission,
            None,
            || Ok(if bound { Expected } else { Unbound }),
            recover,
            || Guitar::Verified("3.10"),
        )
    }

    #[test]
    fn launch_readiness_and_failed_repair_do_not_grant_hotplug_recovery() {
        let (mut service, state) = service(Observation::Unreadable);
        assert!(scan(&mut service).is_err());
        state.set(Observation::Relay {
            address: 10,
            ready: false,
        });
        scan(&mut service).unwrap();
        let startup = service.attachment_key("1-1");
        assert!(!service.attachments["1-1"].open_candidate);
        assert!(
            service.attachments["1-1"]
                .bridge
                .as_ref()
                .unwrap()
                .queued
                .is_none()
        );

        state.set(Observation::Relay {
            address: 10,
            ready: true,
        });
        scan(&mut service).unwrap();
        let initial = initial_job(&service);
        assert_eq!(initial.attachment, startup);
        let permission = service.launch_recovery_permission(&initial).unwrap();
        service.bridge_mut(&startup).unwrap().queued = None;
        service.apply_outcome(initial.clone(), Outcome::Deferred, Instant::now());
        assert_eq!(initial_job(&service), initial);
        assert!(Arc::ptr_eq(
            &permission,
            &service.launch_recovery_permission(&initial).unwrap(),
        ));

        let repairs = Cell::new(0);
        let guitar = identify(&initial, Some(&permission), false, || {
            repairs.set(repairs.get() + 1);
            Err("fake reattach failed".into())
        });
        assert!(matches!(guitar, Guitar::DriverUnbound(_)));
        assert_eq!(repairs.get(), 1);
        service.bridge_mut(&startup).unwrap().queued = None;
        service.apply_outcome(
            initial.clone(),
            Outcome::Finished {
                pod_firmware: Some("3.01"),
                guitar,
            },
            Instant::now(),
        );
        scan(&mut service).unwrap();
        assert!(service.bridge_mut(&startup).unwrap().queued.is_none());

        let mut poll = initial.clone();
        poll.kind = JobKind::PollLinuxGuitar;
        assert!(service.launch_recovery_permission(&poll).is_none());
        assert!(matches!(
            identify(&poll, Some(&permission), false, || {
                panic!("passive check attempted a repair")
            }),
            Guitar::DriverUnbound(_)
        ));
        assert!(matches!(
            identify(&initial, Some(&permission), false, || {
                panic!("failed startup repair was retried")
            }),
            Guitar::DriverUnbound(_)
        ));

        state.set(Observation::Empty);
        scan(&mut service).unwrap();
        state.set(Observation::Relay {
            address: 11,
            ready: true,
        });
        scan(&mut service).unwrap();
        let hotplug = initial_job(&service);
        assert_ne!(hotplug.attachment.generation, startup.generation);
        assert!(service.launch_recovery_permission(&hotplug).is_none());
        assert!(matches!(
            identify(&hotplug, None, false, || {
                panic!("new enumeration attempted launch recovery")
            }),
            Guitar::DriverUnbound(_)
        ));
        assert!(matches!(
            identify(&hotplug, None, true, || {
                panic!("healthy hotplug attempted recovery")
            }),
            Guitar::Verified("3.10")
        ));

        service.bridge_mut(&hotplug.attachment).unwrap().queued = None;
        service.apply_outcome(
            hotplug.clone(),
            Outcome::Finished {
                pod_firmware: Some("3.01"),
                guitar: Guitar::DriverUnbound("unbound".into()),
            },
            Instant::now(),
        );
        assert!(service.needs_guitar_driver_consent(&hotplug.attachment));
        assert!(!service.queue_guitar_refresh(&hotplug.attachment, false));
        assert!(service.queue_guitar_refresh(&hotplug.attachment, true));
        let mut manual = hotplug;
        manual.kind = service
            .bridge_mut(&manual.attachment)
            .unwrap()
            .queued
            .unwrap();
        assert_eq!(manual.kind, JobKind::ReattachGuitarDriver);
        assert!(service.launch_recovery_permission(&manual).is_none());
        let bound = Cell::new(false);
        assert!(matches!(
            identity::with_guitar_driver(
                manual.kind,
                None,
                None,
                || Ok(if bound.get() { Expected } else { Unbound }),
                || {
                    bound.set(true);
                    Ok(())
                },
                || Guitar::Verified("3.10"),
            ),
            Guitar::Verified("3.10")
        ));
    }

    #[test]
    fn empty_unrelated_or_superseded_startup_cannot_grant_recovery() {
        for observation in [Observation::Empty, Observation::Unrelated] {
            let (mut service, state) = service(observation);
            scan(&mut service).unwrap();
            state.set(Observation::Relay {
                address: 10,
                ready: true,
            });
            scan(&mut service).unwrap();
            assert!(
                service
                    .launch_recovery_permission(&initial_job(&service))
                    .is_none()
            );
        }

        let (mut service, state) = service(Observation::Relay {
            address: 10,
            ready: true,
        });
        scan(&mut service).unwrap();
        let old_job = initial_job(&service);
        let old_permission = service.launch_recovery_permission(&old_job).unwrap();
        assert!(old_permission.load(Ordering::Relaxed));
        state.set(Observation::Relay {
            address: 11,
            ready: true,
        });
        scan(&mut service).unwrap();
        assert!(service.launch_recovery_permission(&old_job).is_none());
        assert!(
            service
                .launch_recovery_permission(&initial_job(&service))
                .is_none()
        );
        assert!(matches!(
            identify(&old_job, Some(&old_permission), false, || {
                panic!("superseded worker attempted launch recovery")
            }),
            Guitar::DriverUnbound(_)
        ));
    }
}
