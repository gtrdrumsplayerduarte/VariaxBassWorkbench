use super::*;
use crate::device_lock::LockError;
use inventory::{Inode, probe_with, unique_podxt};
use native::close_once;
use std::cell::Cell;
use std::fs;
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::fs::MetadataExt;
use std::os::unix::{fs::symlink, net::UnixStream};
use std::path::Path as FsPath;
use std::sync::atomic::{AtomicUsize, Ordering};

pub(super) struct Fixture(pub(super) PathBuf);

impl Fixture {
    pub(super) fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "line6-rawmidi-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn lock(&self) -> DeviceLock {
        DeviceLock::acquire_test_lock(&self.0.join("rig")).unwrap()
    }

    fn assert_locked(&self) {
        assert!(matches!(
            DeviceLock::acquire_test_lock(&self.0.join("rig")),
            Err(LockError::Busy)
        ));
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn identity() -> AttachmentIdentity {
    AttachmentIdentity {
        device: PODXT_LIVE_MIDI.device_node(4),
        node: node(),
        usb: Inode(1, 1),
        interface: Inode(1, 2),
        card: Inode(1, 3),
        midi: Inode(1, 4),
    }
}

fn node() -> NodeIdentity {
    NodeIdentity {
        inode: Inode(2, 5),
        rdev: libc::makedev(116, 8),
    }
}

fn selection() -> RawMidiAttachment {
    RawMidiAttachment {
        route: RouteClass::LinuxPodxtRawMidi,
        usb_path: "8-2.1".into(),
        address: 11,
        identity: identity(),
    }
}

fn pair() -> (File, File) {
    let (port, peer) = UnixStream::pair().unwrap();
    peer.set_nonblocking(true).unwrap();
    (
        File::from(OwnedFd::from(port)),
        File::from(OwnedFd::from(peer)),
    )
}

fn assert_unclosed_without_traffic(mut peer: &File) {
    assert_eq!(
        peer.read(&mut [0]).unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );
}

fn assert_closed_without_traffic(mut peer: &File) {
    assert_eq!(peer.read(&mut [0]).unwrap(), 0);
}

#[test]
fn permission_wait_retries_only_eacces_and_is_bounded() {
    let attempts = Cell::new(0);
    let waits = Cell::new(0);
    let opened = permission_retry(
        || {
            attempts.set(attempts.get() + 1);
            if attempts.get() < 4 {
                Err(io::Error::from_raw_os_error(libc::EACCES))
            } else {
                Ok(7)
            }
        },
        || false,
        |duration| {
            assert_eq!(duration, Duration::from_millis(100));
            waits.set(waits.get() + 1);
        },
    )
    .unwrap();
    assert_eq!((opened, attempts.get(), waits.get()), (7, 4, 3));
    attempts.set(0);
    waits.set(0);
    let error = permission_retry::<()>(
        || {
            attempts.set(attempts.get() + 1);
            Err(io::Error::from_raw_os_error(libc::EACCES))
        },
        || false,
        |_| waits.set(waits.get() + 1),
    )
    .unwrap_err();
    assert_eq!(error.raw_os_error(), Some(libc::EACCES));
    assert_eq!((attempts.get(), waits.get()), (21, 20));
    waits.set(0);
    let error = permission_retry::<()>(
        || Err(io::Error::from_raw_os_error(libc::ENOENT)),
        || false,
        |_| waits.set(waits.get() + 1),
    )
    .unwrap_err();
    assert_eq!(error.raw_os_error(), Some(libc::ENOENT));
    assert_eq!(waits.get(), 0);
}

#[test]
fn permission_wait_stops_on_cancellation() {
    let cancelled = Cell::new(false);
    let attempts = Cell::new(0);
    let error = permission_retry::<()>(
        || {
            attempts.set(attempts.get() + 1);
            Err(io::Error::from_raw_os_error(libc::EACCES))
        },
        || cancelled.get(),
        |_| cancelled.set(true),
    )
    .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::Interrupted);
    assert_eq!(attempts.get(), 1);
}

#[test]
fn permission_wait_precedes_verified_open_without_traffic_and_is_logged() {
    use crate::session::with_observer;
    use std::rc::Rc;
    let fixture = Fixture::new();
    let rig = fixture.lock();
    let (port, peer) = pair();
    let mut port = Some(port);
    let attempts = Cell::new(0);
    let events = Rc::new(RefCell::new(Vec::new()));
    let observed = events.clone();
    let link = with_observer(
        Rc::new(move |event| observed.borrow_mut().push(event)),
        || {
            observe_open(|| {
                ScopedRawMidiLink::open_with(
                    &selection(),
                    &rig,
                    || false,
                    || Ok(identity()),
                    |_| {
                        permission_retry(
                            || {
                                attempts.set(attempts.get() + 1);
                                if attempts.get() == 1 {
                                    Err(io::Error::from_raw_os_error(libc::EACCES))
                                } else {
                                    Ok(port.take().unwrap())
                                }
                            },
                            || false,
                            |_| {},
                        )
                    },
                    |_| Ok(node()),
                    close_once,
                )
            })
        },
    )
    .unwrap();
    assert_eq!(attempts.get(), 2);
    assert_unclosed_without_traffic(&peer);
    assert!(
        events
            .borrow()
            .iter()
            .any(|event| event.route == RouteClass::LinuxPodxtRawMidi
                && event.stage == Stage::Retry
                && event.outcome == Outcome::Started
                && event.duration == Some(Duration::from_millis(100)))
    );
    link.finish().unwrap();
    assert_closed_without_traffic(&peer);
}

#[test]
fn fresh_link_uses_one_descriptor_under_the_same_rig_lock() {
    let fixture = Fixture::new();
    let rig = fixture.lock();
    let (port, mut peer) = pair();
    let fd = port.as_raw_fd();
    let probes = Cell::new(0);
    let mut link = ScopedRawMidiLink::open_with(
        &selection(),
        &rig,
        || false,
        || {
            fixture.assert_locked();
            probes.set(probes.get() + 1);
            Ok(identity())
        },
        |device| {
            fixture.assert_locked();
            assert_eq!(probes.get(), 1);
            assert_eq!(device, PODXT_LIVE_MIDI.device_node(4));
            Ok(port)
        },
        |port| {
            assert_eq!(port.as_raw_fd(), fd);
            Ok(node())
        },
        |_| panic!("verified open must transfer ownership"),
    )
    .unwrap();
    assert_eq!(probes.get(), 2);
    assert_unclosed_without_traffic(&peer);
    assert_eq!(link.path(), Path::PodxtMidi);
    link.write(&[0xf0, 0xf7]).unwrap();
    let mut received = [0; 2];
    peer.read_exact(&mut received).unwrap();
    assert_eq!(received, [0xf0, 0xf7]);
    peer.write_all(&[0xf0, 1, 0xf7]).unwrap();
    assert_eq!(
        link.read(Duration::ZERO).unwrap(),
        Some(vec![0xf0, 1, 0xf7])
    );
    link.finish_with(|port| {
        fixture.assert_locked();
        assert_eq!(port.as_raw_fd(), fd);
        close_once(port)
    })
    .unwrap();
    assert_closed_without_traffic(&peer);
    fixture.assert_locked();
    drop(rig);
    drop(fixture.lock());
}

#[test]
fn missing_ambiguous_and_replaced_selections_refuse_before_open() {
    let fixture = Fixture::new();
    let rig = fixture.lock();
    let mut replacement = identity();
    replacement.usb = Inode(1, 10);
    for (reply, evidence) in [
        (Err("no PODxt Live USB attachment".into()), "no PODxt"),
        (
            Err("multiple PODxt Live ALSA MIDI cards".into()),
            "multiple",
        ),
        (Ok(replacement), "changed"),
    ] {
        let error = ScopedRawMidiLink::open_with(
            &selection(),
            &rig,
            || false,
            {
                let mut reply = Some(reply);
                move || reply.take().unwrap()
            },
            |_| panic!("never open a refused attachment"),
            |_| unreachable!(),
            |_| unreachable!(),
        )
        .err()
        .unwrap();
        assert!(
            matches!(error.failure, RawMidiOpenFailure::Attachment(ref reason) if reason.contains(evidence))
        );
        assert!(error.cleanup.is_none());
    }
}

#[test]
fn replacement_after_open_closes_once_before_yielding_a_link() {
    let fixture = Fixture::new();
    let rig = fixture.lock();
    let (port, peer) = pair();
    let fd = port.as_raw_fd();
    let probe = Cell::new(0);
    let error = ScopedRawMidiLink::open_with(
        &selection(),
        &rig,
        || false,
        || {
            let mut result = identity();
            if probe.replace(1) > 0 {
                result.midi = Inode(1, 10);
            }
            Ok(result)
        },
        |_| Ok(port),
        |_| Ok(node()),
        |port| {
            fixture.assert_locked();
            assert_eq!(fd, port.as_raw_fd());
            close_once(port)
        },
    )
    .err()
    .unwrap();
    assert!(
        matches!(error.failure, RawMidiOpenFailure::Attachment(ref reason) if reason.contains("changed"))
    );
    assert!(error.cleanup.is_none());
    assert_closed_without_traffic(&peer);
}

#[test]
fn wrong_descriptor_is_refused_even_with_the_same_device_number() {
    let fixture = Fixture::new();
    let rig = fixture.lock();
    let (port, peer) = pair();
    let error = ScopedRawMidiLink::open_with(
        &selection(),
        &rig,
        || false,
        || Ok(identity()),
        |_| Ok(port),
        |port| {
            let mut wrong = node();
            wrong.inode = Inode(2, port.metadata()?.ino());
            assert_ne!(wrong, node());
            Ok(wrong)
        },
        close_once,
    )
    .err()
    .unwrap();
    assert!(matches!(error.failure, RawMidiOpenFailure::WrongDescriptor));
    assert!(error.cleanup.is_none());
    assert_closed_without_traffic(&peer);
}

#[test]
fn non_character_descriptor_and_open_failure_report_different_stages() {
    let fixture = Fixture::new();
    let rig = fixture.lock();
    let (port, peer) = pair();
    let error = ScopedRawMidiLink::open_with(
        &selection(),
        &rig,
        || false,
        || Ok(identity()),
        |_| Ok(port),
        |port| NodeIdentity::from_metadata(&port.metadata()?),
        close_once,
    )
    .err()
    .unwrap();
    assert!(
        matches!(error.failure, RawMidiOpenFailure::Descriptor(ref error) if error.kind() == io::ErrorKind::InvalidData)
    );
    assert_closed_without_traffic(&peer);

    let error = ScopedRawMidiLink::open_with(
        &selection(),
        &rig,
        || false,
        || Ok(identity()),
        |_| Err(io::Error::from_raw_os_error(libc::EACCES)),
        |_| unreachable!(),
        |_| panic!("there is no descriptor to close"),
    )
    .err()
    .unwrap();
    assert!(
        matches!(error.failure, RawMidiOpenFailure::Open(ref error) if error.raw_os_error() == Some(libc::EACCES))
    );
    assert!(error.cleanup.is_none());
}

#[test]
fn cancellation_before_or_during_open_does_not_return_a_link() {
    let fixture = Fixture::new();
    let rig = fixture.lock();
    for cancellation_poll in 1..=4 {
        let (port, peer) = pair();
        let polls = Cell::new(0);
        let opens = Cell::new(0);
        let closes = Cell::new(0);
        let opened = usize::from(cancellation_poll >= 3);
        let error = ScopedRawMidiLink::open_with(
            &selection(),
            &rig,
            || {
                polls.set(polls.get() + 1);
                polls.get() == cancellation_poll
            },
            || Ok(identity()),
            |_| {
                opens.set(opens.get() + 1);
                Ok(port)
            },
            |_| Ok(node()),
            |port| {
                fixture.assert_locked();
                closes.set(closes.get() + 1);
                close_once(port)
            },
        )
        .err()
        .unwrap();
        assert!(matches!(error.failure, RawMidiOpenFailure::Cancelled));
        assert!(error.cleanup.is_none());
        assert_eq!(opens.get(), opened);
        assert_eq!(closes.get(), opened);
        assert_closed_without_traffic(&peer);
    }
}

#[test]
fn cancellation_keeps_independent_checked_close_error() {
    let fixture = Fixture::new();
    let rig = fixture.lock();
    let (port, peer) = pair();
    let opened = Cell::new(false);
    use crate::session::{Outcome, with_observer};
    use std::{cell::RefCell, rc::Rc};

    let events = Rc::new(RefCell::new(Vec::new()));
    let observed = events.clone();
    let error = with_observer(
        Rc::new(move |event| observed.borrow_mut().push(event)),
        || {
            observe_open(|| {
                ScopedRawMidiLink::open_with(
                    &selection(),
                    &rig,
                    || opened.get(),
                    || Ok(identity()),
                    |_| {
                        opened.set(true);
                        Ok(port)
                    },
                    |_| panic!("cancellation already requested"),
                    |port| {
                        fixture.assert_locked();
                        close_once(port)?;
                        Err(io::Error::from_raw_os_error(libc::EIO))
                    },
                )
            })
            .err()
            .unwrap()
        },
    );
    let events = events.borrow();
    let facts: Vec<_> = events
        .iter()
        .filter(|event| event.route == RouteClass::LinuxPodxtRawMidi)
        .collect();
    assert_eq!(facts.len(), 4);
    assert_eq!(
        (facts[0].stage, facts[0].outcome),
        (Stage::Open, Outcome::Started)
    );
    assert_eq!(
        (facts[3].stage, facts[3].outcome),
        (Stage::Open, Outcome::Cancelled)
    );
    assert_eq!(facts[1].outcome, Outcome::Started);
    assert_eq!(facts[2].outcome, Outcome::Failed);
    assert!(facts[2].duration.is_some());
    assert!(facts[1..3].iter().all(|event| {
        event.route == RouteClass::LinuxPodxtRawMidi
            && event.stage == Stage::Release
            && event.request.is_none()
            && event.reply_kind.is_none()
    }));
    assert!(matches!(error.failure, RawMidiOpenFailure::Cancelled));
    assert!(error.to_string().contains("checked close failed"));
    let cleanup = error.cleanup.unwrap();
    assert_eq!(cleanup.device, error.device);
    assert_eq!(cleanup.source.raw_os_error(), Some(libc::EIO));
    assert_closed_without_traffic(&peer);
}

#[test]
fn successful_and_failed_finish_transfer_the_fd_once_without_a_drop_close() {
    let fixture = Fixture::new();
    let rig = fixture.lock();
    for errno in [None, Some(libc::EINTR), Some(libc::EIO)] {
        let (port, peer) = pair();
        let fd = port.as_raw_fd();
        let link = ScopedRawMidiLink::open_with(
            &selection(),
            &rig,
            || false,
            || Ok(identity()),
            |_| Ok(port),
            |_| Ok(node()),
            |_| unreachable!(),
        )
        .unwrap();
        let mut retained = None;
        let result = link.finish_with(|port| {
            fixture.assert_locked();
            assert_eq!(port.as_raw_fd(), fd);
            // Keep the transferred number live to detect a second close by
            // the transport after the injected result.
            retained = Some(port);
            errno.map_or(Ok(()), |errno| Err(io::Error::from_raw_os_error(errno)))
        });
        assert_eq!(
            result
                .err()
                .map(|error| error.source.raw_os_error().unwrap()),
            errno
        );
        assert_unclosed_without_traffic(&peer);
        drop(retained.unwrap());
        assert_closed_without_traffic(&peer);
    }
}

#[test]
fn public_selection_is_inactive_in_test_builds() {
    let fixture = Fixture::new();
    assert!(
        RawMidiAttachment::select_podxt_live(&fixture.lock(), "8-2.1", 11)
            .unwrap_err()
            .contains("Test builds")
    );
}

struct InventoryFixture {
    root: Fixture,
    usb: PathBuf,
    sound: PathBuf,
    card: PathBuf,
    midi: PathBuf,
}

impl InventoryFixture {
    fn new() -> Self {
        let root = Fixture::new();
        let usb = root.0.join("bus/usb/devices");
        let sound = root.0.join("class/sound");
        let physical = root.0.join("devices/pci/usb8/8-2.1");
        let interface = physical.join("8-2.1:1.0");
        let card = interface.join("sound/card4");
        let midi = card.join("midiC4D0");
        for dir in [&usb, &sound, &midi] {
            fs::create_dir_all(dir).unwrap();
        }
        fs::write(physical.join("idVendor"), "0e41\n").unwrap();
        fs::write(physical.join("idProduct"), "4650\n").unwrap();
        fs::write(physical.join("devnum"), "11\n").unwrap();
        symlink("../../drivers/snd_usb_pod", interface.join("driver")).unwrap();
        symlink(&physical, usb.join("8-2.1")).unwrap();
        symlink(&interface, usb.join("8-2.1:1.0")).unwrap();
        symlink(&card, sound.join("card4")).unwrap();
        symlink(&midi, sound.join("midiC4D0")).unwrap();
        fs::write(card.join("id"), "PODxtLive\n").unwrap();
        fs::write(midi.join("dev"), "116:8\n").unwrap();
        Self {
            root,
            usb,
            sound,
            card,
            midi,
        }
    }

    fn probe(&self, address: u8) -> Result<AttachmentIdentity, String> {
        probe_with(&self.root.0, "8-2.1", address, |device| {
            assert_eq!(device, FsPath::new("/dev/snd/midiC4D0"));
            Ok(node())
        })
    }
}

#[test]
fn synthetic_inventory_binds_usb_generation_to_card_and_device_number() {
    let tree = InventoryFixture::new();
    let selected = tree.probe(11).unwrap();
    assert_eq!(selected.node, node());
    assert!(tree.probe(12).unwrap_err().contains("changed"));

    // Replace the MIDI sysfs entry at the same path and device number.
    fs::rename(&tree.midi, tree.card.join("retained-old-midi")).unwrap();
    fs::create_dir(&tree.midi).unwrap();
    fs::write(tree.midi.join("dev"), "116:8\n").unwrap();
    assert_ne!(tree.probe(11).unwrap(), selected);

    fs::write(tree.midi.join("dev"), "116:9\n").unwrap();
    assert!(tree.probe(11).unwrap_err().contains("device number"));
}

#[test]
fn synthetic_inventory_rejects_detached_and_ambiguous_topology() {
    let tree = InventoryFixture::new();
    symlink(&tree.card, tree.sound.join("card5")).unwrap();
    assert!(
        tree.probe(11)
            .unwrap_err()
            .contains("multiple PODxt Live ALSA MIDI cards")
    );
    fs::remove_file(tree.sound.join("card5")).unwrap();

    fs::remove_file(tree.sound.join("midiC4D0")).unwrap();
    let other = tree.root.0.join("devices/another-card/midiC4D0");
    fs::create_dir_all(&other).unwrap();
    symlink(other, tree.sound.join("midiC4D0")).unwrap();
    assert!(tree.probe(11).unwrap_err().contains("not beneath"));

    let second = tree.usb.join("8-2.2");
    fs::create_dir(&second).unwrap();
    fs::write(second.join("idVendor"), "0e41\n").unwrap();
    fs::write(second.join("idProduct"), "4650\n").unwrap();
    assert!(
        tree.probe(11)
            .unwrap_err()
            .contains("multiple PODxt Live USB attachments")
    );
}

#[test]
fn scoped_input_opens_read_only_and_finishes_under_the_held_rig() {
    let fixture = Fixture::new();
    let rig = fixture.lock();
    let device = fixture.0.join("fake-midi");
    fs::write(&device, [0xc0, 127]).unwrap();
    let mut selected = selection();
    selected.identity.device = device;
    let expected = || {
        let mut observed = identity();
        observed.device.clone_from(&selected.identity.device);
        Ok(observed)
    };
    let port = open_verified_port(
        &selected,
        || false,
        expected,
        open_read_only_file,
        |mut port| {
            assert_eq!(
                port.write(&[0xff]).unwrap_err().raw_os_error(),
                Some(libc::EBADF)
            );
            Ok(node())
        },
        |_| unreachable!(),
    )
    .unwrap();
    let mut input = ScopedRawMidiInput {
        port: Some(port),
        device: selected.identity.device.clone(),
        _rig: &rig,
    };
    assert_eq!(input.read(Duration::ZERO).unwrap(), Some(vec![0xc0, 127]));
    input
        .finish_with(|port| {
            fixture.assert_locked();
            close_once(port)
        })
        .unwrap();
    assert_eq!(fs::read(selected.identity.device).unwrap(), [0xc0, 127]);
    fixture.assert_locked();
}

#[test]
fn scoped_input_rejects_a_symlink_and_preserves_a_checked_close_failure() {
    let fixture = Fixture::new();
    let rig = fixture.lock();
    let node_path = fixture.0.join("node");
    let alias = fixture.0.join("alias");
    fs::write(&node_path, []).unwrap();
    symlink(node_path, &alias).unwrap();
    assert_eq!(
        open_read_only_file(&alias).unwrap_err().raw_os_error(),
        Some(libc::ELOOP)
    );

    let (port, peer) = pair();
    let input = ScopedRawMidiInput {
        port: Some(port),
        device: alias,
        _rig: &rig,
    };
    let fd = input.port.as_ref().unwrap().as_raw_fd();
    let error = input
        .finish_with(|port| {
            fixture.assert_locked();
            assert_eq!(port.as_raw_fd(), fd);
            close_once(port)?;
            Err(io::Error::from_raw_os_error(libc::EINTR))
        })
        .unwrap_err();
    assert_eq!(error.source.raw_os_error(), Some(libc::EINTR));
    assert_closed_without_traffic(&peer);
    fixture.assert_locked();
}

#[test]
fn scoped_receive_observer_ends_before_checked_close_releases_the_rig() {
    use crate::{
        family::podxt::{Location, save_notification},
        midi::{Event, ReceiveObserver},
        session::{Quiet, Session, testing::AllowAll},
    };

    #[derive(Default)]
    struct Coverage {
        save: Cell<Option<Location>>,
        lost: Cell<bool>,
    }

    impl ReceiveObserver for Coverage {
        fn event(&self, event: &Event) {
            if let Event::Sysex(frame) = event {
                self.save.set(save_notification(frame));
            }
        }

        fn gap(&self) {
            self.lost.set(true);
        }
    }

    let fixture = Fixture::new();
    let rig = fixture.lock();
    let (port, mut peer) = pair();
    let mut link = ScopedRawMidiLink::open_with(
        &selection(),
        &rig,
        || false,
        || Ok(identity()),
        |_| Ok(port),
        |_| Ok(node()),
        |_| unreachable!(),
    )
    .unwrap();

    let coverage = Coverage::default();
    {
        let mut log = Quiet;
        let mut session =
            Session::new(&mut link, &AllowAll, &mut log).with_receive_observer(&coverage);
        peer.write_all(&[0xf0, 0, 1, 12, 3, 0x24, 1, 6, 0xf7])
            .unwrap();
        assert!(session.poll(Duration::ZERO).unwrap().is_some());
        assert_eq!(coverage.save.get(), Location::tone_from_label("2C"));
        assert!(!coverage.lost.get());
        session.receive_gap();
    }
    link.finish_with(|port| {
        fixture.assert_locked();
        assert!(coverage.lost.get());
        close_once(port)
    })
    .unwrap();
    assert_closed_without_traffic(&peer);
    drop(rig);
    let _next = fixture.lock();
}

#[test]
fn passive_read_observations_discard_empty_polls_and_private_error_text() {
    use crate::session::{Observation, with_observer};
    use std::{cell::RefCell, rc::Rc};

    let records = Rc::new(RefCell::new(Vec::<Observation>::new()));
    let sink = Rc::clone(&records);
    with_observer(Rc::new(move |event| sink.borrow_mut().push(event)), || {
        for _ in 0..128 {
            assert_eq!(observe_passive_read(|| Ok(None)), Ok(None));
        }
        assert_eq!(
            observe_passive_read(|| Ok(Some(vec![0xc0, 0x42]))),
            Ok(Some(vec![0xc0, 0x42]))
        );
        assert_eq!(
            observe_passive_read(|| Err("private ALSA path".into())),
            Err("private ALSA path".into())
        );
    });
    let records = records.borrow();
    assert_eq!(records.len(), 2);
    assert!(records.iter().all(|event| {
        event.route == RouteClass::LinuxPodxtRawMidi
            && event.stage == Stage::Boundary(Boundary::RawInputRead)
            && event.request.is_none()
            && event.reply_kind.is_none()
    }));
    assert_eq!(records[0].outcome, Outcome::Packet);
    assert_eq!(records[1].outcome, Outcome::Failed);
}

#[test]
fn synthetic_bean_usb_selection_refuses_pro_and_detects_detach() {
    use crate::family::podxt::profile::{SharcProduct, SharcProfile};

    let tree = InventoryFixture::new();
    let profile = SharcProfile::for_file_id(SharcProduct::Podxt.file_id()).unwrap();
    let usb = profile.static_usb_id.unwrap();
    let expected = (usb.vid, usb.pid);
    let physical = tree.usb.join("8-2.1");
    fs::write(physical.join("idProduct"), "5044\n").unwrap();
    assert_eq!(unique_podxt(&tree.usb, expected).unwrap(), physical);
    let bean_identity = crate::identity::Identity::parse(&[
        0xf0, 0x7e, 0x7f, 0x06, 0x02, 0x00, 0x01, 0x0c, 0x03, 0x00, 0x02, 0x00, 0x00, 0x03, 0x00,
        0x01, 0xf7,
    ])
    .unwrap();
    assert!(profile.matches_identity(&bean_identity));
    let live_identity = crate::identity::Identity::parse(&[
        0xf0, 0x7e, 0x7f, 0x06, 0x02, 0x00, 0x01, 0x0c, 0x03, 0x00, 0x0a, 0x00, 0x00, 0x03, 0x00,
        0x01, 0xf7,
    ])
    .unwrap();
    assert!(!profile.matches_identity(&live_identity));
    fs::write(physical.join("idProduct"), "5050\n").unwrap();
    assert!(unique_podxt(&tree.usb, expected).is_err());
    fs::write(physical.join("idProduct"), "5044\n").unwrap();
    let rig = tree.root.lock();
    let admission = |reply: &crate::identity::Identity| {
        unique_podxt(&tree.usb, expected)?;
        if !profile.matches_identity(reply) {
            return Err("wrong PODxt identity member".to_owned());
        }
        Ok(identity())
    };
    let wrong = ScopedRawMidiLink::open_with(
        &selection(),
        &rig,
        || false,
        || admission(&live_identity),
        |_| panic!("wrong member must not open a link"),
        |_| unreachable!(),
        |_| unreachable!(),
    )
    .err()
    .unwrap();
    assert!(matches!(
        wrong.failure,
        RawMidiOpenFailure::Attachment(ref reason) if reason.contains("wrong PODxt identity member")
    ));

    let (port, peer) = pair();
    let link = ScopedRawMidiLink::open_with(
        &selection(),
        &rig,
        || false,
        || admission(&bean_identity),
        |_| Ok(port),
        |_| Ok(node()),
        |_| unreachable!(),
    )
    .unwrap();
    fs::remove_file(&physical).unwrap();
    assert!(unique_podxt(&tree.usb, expected).is_err());
    link.finish_with(|port| {
        tree.root.assert_locked();
        close_once(port)
    })
    .unwrap();
    assert_closed_without_traffic(&peer);
}

// These fixtures reuse the Live-shaped sentinel node and Unix socket solely to
// exercise the existing generic selection/close seam. They do not assert a
// bean/Pro ALSA card name, node, interface endpoint, or production route.
fn synthetic_sharc_identity(member: u8) -> crate::identity::Identity {
    crate::identity::Identity::parse(&[
        0xf0, 0x7e, 0x7f, 0x06, 0x02, 0x00, 0x01, 0x0c, 0x03, 0x00, member, 0x00, 0, 0, 0, 0, 0xf7,
    ])
    .unwrap()
}

#[test]
fn synthetic_desktop_and_pro_selection_reject_cross_sku_and_live_at_both_boundaries() {
    use crate::family::podxt::profile::{SharcProduct, SharcProfile};

    let products = [
        (SharcProduct::Podxt, 0x5044, 0x02),
        (SharcProduct::PodxtPro, 0x5050, 0x05),
        (SharcProduct::PodxtLive, 0x4650, 0x0a),
    ];
    for (product, expected_pid, expected_member) in &products[..2] {
        let tree = InventoryFixture::new();
        let physical = tree.usb.join("8-2.1");
        let profile = SharcProfile::for_file_id(product.file_id()).unwrap();
        let usb = profile.static_usb_id.unwrap();
        assert_eq!((usb.vid, usb.pid), (0x0e41, *expected_pid));
        let rig = tree.root.lock();
        for (_, actual_pid, actual_member) in products {
            fs::write(physical.join("idProduct"), format!("{actual_pid:04x}\n")).unwrap();
            let discovery = unique_podxt(&tree.usb, (usb.vid, usb.pid));
            assert_eq!(discovery.is_ok(), actual_pid == *expected_pid);
            let reply = synthetic_sharc_identity(actual_member);
            assert_eq!(
                profile.matches_identity(&reply),
                actual_member == *expected_member
            );
            assert!(!profile.matches_verified_identity(&reply));
            if actual_pid != *expected_pid {
                let error = ScopedRawMidiLink::open_with(
                    &selection(),
                    &rig,
                    || false,
                    || {
                        unique_podxt(&tree.usb, (usb.vid, usb.pid))?;
                        Ok(identity())
                    },
                    |_| panic!("wrong USB product must not open"),
                    |_| unreachable!(),
                    |_| unreachable!(),
                )
                .err()
                .unwrap();
                assert!(matches!(error.failure, RawMidiOpenFailure::Attachment(_)));
            }
        }
        // Identity refusal occurs after matching USB selection, before any open.
        fs::write(physical.join("idProduct"), format!("{expected_pid:04x}\n")).unwrap();
        for (_, _, other_member) in products {
            if other_member == *expected_member {
                continue;
            }
            let error = ScopedRawMidiLink::open_with(
                &selection(),
                &rig,
                || false,
                || {
                    unique_podxt(&tree.usb, (usb.vid, usb.pid))?;
                    if !profile.matches_identity(&synthetic_sharc_identity(other_member)) {
                        return Err("wrong PODxt identity member".into());
                    }
                    Ok(identity())
                },
                |_| panic!("wrong member must not open"),
                |_| unreachable!(),
                |_| unreachable!(),
            )
            .err()
            .unwrap();
            assert!(
                matches!(error.failure, RawMidiOpenFailure::Attachment(ref reason)
                if reason.contains("wrong PODxt identity member"))
            );
        }
        // The real Live-only Linux probe must refuse the desktop/Pro USB ID.
        assert!(tree.probe(11).is_err());
        fs::write(physical.join("idProduct"), "4650\n").unwrap();
        assert!(tree.probe(11).is_ok());
    }
}

#[test]
fn synthetic_desktop_and_pro_release_once_and_detach_closes_without_traffic() {
    use crate::family::podxt::profile::{SharcProduct, SharcProfile};

    for product in [SharcProduct::Podxt, SharcProduct::PodxtPro] {
        let profile = SharcProfile::for_file_id(product.file_id()).unwrap();
        let usb = profile.static_usb_id.unwrap();
        for close_fails in [false, true] {
            let tree = InventoryFixture::new();
            let physical = tree.usb.join("8-2.1");
            fs::write(physical.join("idProduct"), format!("{:04x}\n", usb.pid)).unwrap();
            let rig = tree.root.lock();
            let (port, mut peer) = pair();
            let mut link = ScopedRawMidiLink::open_with(
                &selection(),
                &rig,
                || false,
                || {
                    unique_podxt(&tree.usb, (usb.vid, usb.pid))?;
                    assert!(profile.matches_identity(&synthetic_sharc_identity(
                        profile.identity_member as u8
                    )));
                    Ok(identity())
                },
                |_| Ok(port),
                |_| Ok(node()),
                |_| unreachable!(),
            )
            .unwrap();
            link.write(&[0xf0, 0xf7]).unwrap();
            let mut received = [0; 2];
            peer.read_exact(&mut received).unwrap();
            assert_eq!(received, [0xf0, 0xf7]);
            let closes = Cell::new(0);
            let result = link.finish_with(|port| {
                tree.root.assert_locked();
                closes.set(closes.get() + 1);
                close_once(port)?;
                if close_fails {
                    Err(io::Error::from_raw_os_error(libc::EINTR))
                } else {
                    Ok(())
                }
            });
            assert_eq!(result.is_err(), close_fails);
            if let Err(error) = result {
                assert_eq!(error.source.raw_os_error(), Some(libc::EINTR));
            }
            assert_eq!(closes.get(), 1);
            assert_closed_without_traffic(&peer);
            tree.root.assert_locked();
        }

        // Loss after admission is observed by the fake discovery check and
        // the owned descriptor is still checked closed exactly once.
        let tree = InventoryFixture::new();
        let physical = tree.usb.join("8-2.1");
        fs::write(physical.join("idProduct"), format!("{:04x}\n", usb.pid)).unwrap();
        let rig = tree.root.lock();
        let (port, peer) = pair();
        let link = ScopedRawMidiLink::open_with(
            &selection(),
            &rig,
            || false,
            || {
                unique_podxt(&tree.usb, (usb.vid, usb.pid))?;
                Ok(identity())
            },
            |_| Ok(port),
            |_| Ok(node()),
            |_| unreachable!(),
        )
        .unwrap();
        fs::remove_file(&physical).unwrap();
        assert!(unique_podxt(&tree.usb, (usb.vid, usb.pid)).is_err());
        let closes = Cell::new(0);
        link.finish_with(|port| {
            tree.root.assert_locked();
            closes.set(closes.get() + 1);
            close_once(port)
        })
        .unwrap();
        assert_eq!(closes.get(), 1);
        assert_closed_without_traffic(&peer);

        // Detachment between open and revalidation closes the acquired port
        // once and never returns a usable link or emits bytes.
        let tree = InventoryFixture::new();
        let physical = tree.usb.join("8-2.1");
        fs::write(physical.join("idProduct"), format!("{:04x}\n", usb.pid)).unwrap();
        let rig = tree.root.lock();
        let (port, peer) = pair();
        let probes = Cell::new(0);
        let closes = Cell::new(0);
        let error = ScopedRawMidiLink::open_with(
            &selection(),
            &rig,
            || false,
            || {
                if probes.replace(probes.get() + 1) == 1 {
                    fs::remove_file(&physical).unwrap();
                }
                unique_podxt(&tree.usb, (usb.vid, usb.pid))?;
                Ok(identity())
            },
            |_| Ok(port),
            |_| Ok(node()),
            |port| {
                closes.set(closes.get() + 1);
                close_once(port)
            },
        )
        .err()
        .unwrap();
        assert!(matches!(error.failure, RawMidiOpenFailure::Attachment(_)));
        assert!(error.cleanup.is_none());
        assert_eq!(probes.get(), 2);
        assert_eq!(closes.get(), 1);
        assert_closed_without_traffic(&peer);
        tree.root.assert_locked();
    }
}
