use super::*;
use crate::family::spider_v::{IdentityResult, identify};
use crate::gate::{GatePolicy, Operation};
use crate::session::Quiet;
use std::cell::Cell;
use std::rc::Rc;

fn record(seconds: u64, bytes: &[u8]) -> Vec<u8> {
    let mut frame = vec![0; 32];
    frame[1] = bytes.len().try_into().unwrap();
    frame[8..16].copy_from_slice(&seconds.to_ne_bytes());
    frame[16..16 + bytes.len()].copy_from_slice(bytes);
    frame
}

struct Fake {
    now: Duration,
    reads: VecDeque<io::Result<Vec<u8>>>,
    sends: Rc<Cell<usize>>,
    closes: Rc<Cell<usize>>,
    close_fails: bool,
}

impl Link for Fake {
    fn path(&self) -> Path {
        IDENTITY_PATH
    }
    fn write(&mut self, bytes: &[u8]) -> Result<(), String> {
        assert_eq!(bytes, crate::identity::REQUEST);
        self.sends.set(self.sends.get() + 1);
        Ok(())
    }
    fn read(&mut self, _: Duration) -> Result<Option<Vec<u8>>, String> {
        panic!("use timestamped records")
    }
    fn elapsed(&self) -> Duration {
        self.now
    }
    fn pause(&mut self, wait: Duration) {
        self.now += wait;
    }
}

impl TimestampPort for Fake {
    fn timestamp(&self) -> io::Result<Duration> {
        Ok(self.now)
    }
    fn read_records(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let bytes = self
            .reads
            .pop_front()
            .unwrap_or_else(|| Err(io::ErrorKind::WouldBlock.into()))?;
        buffer[..bytes.len()].copy_from_slice(&bytes);
        Ok(bytes.len())
    }
    fn close(self) -> Result<(), String> {
        self.closes.set(self.closes.get() + 1);
        if self.close_fails {
            Err("fake close failed".into())
        } else {
            Ok(())
        }
    }
}

struct Allow;
impl GatePolicy for Allow {
    fn allows(&self, operation: Operation) -> bool {
        operation == Operation::SpiderV30Identity
    }
}

fn ready(replies: impl IntoIterator<Item = io::Result<Vec<u8>>>) -> Fake {
    Fake {
        now: Duration::from_secs(2),
        reads: std::iter::once(Err(io::ErrorKind::WouldBlock.into()))
            .chain(replies)
            .collect(),
        sends: Rc::default(),
        closes: Rc::default(),
        close_fails: false,
    }
}

#[test]
fn stale_frames_are_discarded_and_split_replies_are_assembled_across_polls() {
    let universal = [
        0xf0, 0x7e, 0x7f, 6, 2, 0, 1, 0x0c, 0, 0, 0, 0, 0, 0, 0, 0, 0xf7,
    ];
    let mut detail = vec![0xf0, 0, 1, 0x0c, 0x22, 0, 0, 0, 6, 2];
    detail.resize(22, 0);
    detail.extend_from_slice(b"main\0\xf7");
    let fake = ready([
        Ok(record(1, &[0xf0, 0x7e])),
        Ok(record(3, &universal[..7])),
        Err(io::ErrorKind::WouldBlock.into()),
        Ok([
            record(3, &universal[7..]),
            record(3, &detail[..16]),
            record(3, &detail[16..]),
        ]
        .concat()),
    ]);
    let sends = fake.sends.clone();
    let closes = fake.closes.clone();
    let report = identify(
        SpiderLink::new(Member::V30, fake),
        &Allow,
        &mut Quiet,
        || false,
    );
    assert!(report.is_identified(), "{report:?}");
    assert_eq!(sends.get(), 1);
    assert_eq!(closes.get(), 1);
}

#[test]
fn disconnect_timeout_and_stop_close_both_directions_once() {
    for (replies, stop, expected) in [
        (
            vec![Err(io::Error::from_raw_os_error(libc::ENODEV))],
            false,
            IdentityResult::Disconnected,
        ),
        (
            vec![Ok(record(2, &[0xf0, 0x7e, 0xf7]))],
            false,
            IdentityResult::Timeout,
        ),
        (vec![], true, IdentityResult::Stopped),
    ] {
        let fake = ready(replies);
        let sends = fake.sends.clone();
        let closes = fake.closes.clone();
        let report = identify(
            SpiderLink::new(Member::V30, fake),
            &Allow,
            &mut Quiet,
            || stop,
        );
        assert_eq!(report.result, expected);
        assert_eq!(report.release, Ok(()));
        assert_eq!(sends.get(), usize::from(!stop));
        assert_eq!(closes.get(), 1);
    }
}

#[test]
fn malformed_record_and_close_failure_remain_separate() {
    let mut fake = ready([Ok(vec![0; 31])]);
    fake.close_fails = true;
    let closes = fake.closes.clone();
    let report = identify(
        SpiderLink::new(Member::V30, fake),
        &Allow,
        &mut Quiet,
        || false,
    );
    assert!(matches!(report.result, IdentityResult::Transport(_)));
    assert_eq!(report.release, Err("fake close failed".into()));
    assert_eq!(closes.get(), 1);
}

#[test]
fn open_errors_distinguish_busy_and_inaccessible() {
    for (errno, text) in [(libc::EBUSY, "busy"), (libc::EACCES, "inaccessible")] {
        assert!(
            describe_open(Member::V30, io::Error::from_raw_os_error(errno))
                .to_string()
                .contains(text)
        );
    }
}

#[test]
fn synthetic_sysfs_selects_only_the_unique_v30_and_its_midi_node() {
    use std::{fs, os::unix::fs::symlink};

    let temp = super::super::tests::Fixture::new();
    let root = &temp.0;
    let usb_index = root.join("bus/usb/devices");
    let sound = root.join("class/sound");
    fs::create_dir_all(&usb_index).unwrap();
    fs::create_dir_all(&sound).unwrap();
    let probe = || {
        inventory::probe_spider_with(root, Member::V30, |path| {
            assert_eq!(path, std::path::Path::new("/dev/snd/midiC6D2"));
            Ok(NodeIdentity {
                inode: inventory::Inode(1, 2),
                rdev: libc::makedev(116, 10),
            })
        })
    };
    assert!(probe().unwrap_err().contains("no Spider V30"));
    let usb = root.join("devices/3-2");
    let card = usb.join("3-2:1.0/sound/card6");
    let midi = card.join("midiC6D2");
    let interface = usb.join("3-2:1.1");
    let create_usb = |path: &std::path::Path, pid| {
        fs::create_dir_all(path).unwrap();
        fs::write(path.join("idVendor"), "0e41").unwrap();
        fs::write(path.join("idProduct"), pid).unwrap();
    };
    create_usb(&usb, "5068");
    create_usb(&usb_index.join("3-3"), "5069");
    fs::create_dir_all(&midi).unwrap();
    fs::create_dir_all(&interface).unwrap();
    for (file, value) in [
        (usb.join("devnum"), "12"),
        (usb.join("bConfigurationValue"), "1"),
        (interface.join("bInterfaceClass"), "01"),
        (interface.join("bInterfaceSubClass"), "03"),
        (midi.join("dev"), "116:10"),
    ] {
        fs::write(file, value).unwrap();
    }
    symlink("snd-usb-audio", interface.join("driver")).unwrap();
    symlink(&usb, usb_index.join("3-2")).unwrap();
    symlink(&interface, usb_index.join("3-2:1.1")).unwrap();
    symlink(&card, sound.join("card6")).unwrap();
    symlink(&midi, sound.join("midiC6D2")).unwrap();
    let (path, address, identity) = probe().unwrap();
    assert_eq!((path.as_str(), address), ("3-2", 12));
    let selected = RawMidiAttachment {
        usb_path: path,
        address,
        identity,
        route: route(Member::V30),
    };
    fs::create_dir(card.join("midiC6D3")).unwrap();
    symlink(card.join("midiC6D3"), sound.join("midiC6D3")).unwrap();
    assert!(probe().unwrap_err().contains("several ALSA MIDI ports"));
    fs::remove_file(sound.join("midiC6D3")).unwrap();
    fs::rename(&midi, card.join("old-midi")).unwrap();
    fs::create_dir(&midi).unwrap();
    fs::write(midi.join("dev"), "116:10").unwrap();
    assert!(
        selected
            .matches(probe().unwrap().2)
            .unwrap_err()
            .contains("changed")
    );
    create_usb(&usb_index.join("3-3"), "5068");
    assert!(probe().unwrap_err().contains("multiple Spider V30"));

    fs::rename(&interface, usb.join("3-2:1.3")).unwrap();
    fs::write(usb.join("idProduct"), "506f").unwrap();
    fs::write(usb.join("3-2:1.0/bInterfaceClass"), "01").unwrap();
    fs::write(usb.join("3-2:1.0/bInterfaceSubClass"), "01").unwrap();
    let (path, address, _) = inventory::probe_spider_with(root, Member::V20, |node| {
        assert_eq!(node, std::path::Path::new("/dev/snd/midiC6D2"));
        Ok(NodeIdentity {
            inode: inventory::Inode(1, 2),
            rdev: libc::makedev(116, 10),
        })
    })
    .unwrap();
    assert_eq!((path.as_str(), address), ("3-2", 12));
}
