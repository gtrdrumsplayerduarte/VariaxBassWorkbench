use super::*;
use crate::{
    gate::GatePolicy,
    identity,
    session::{Quiet, RouteClass},
};
use std::{cell::Cell, collections::VecDeque};

const ROUTES: [RouteClass; 7] = [
    RouteClass::LinuxVariaxUsbInterface,
    RouteClass::MacVariaxUsbInterface,
    RouteClass::WindowsVariaxUsbInterface,
    RouteClass::LinuxVariaxViaPodxtUsb,
    RouteClass::MacVariaxViaPodxtUsb,
    RouteClass::MacVariaxViaPodxtInterrupt,
    RouteClass::WindowsVariaxViaPodxtUsb,
];

struct ReadOnly;

impl GatePolicy for ReadOnly {
    fn allows(&self, operation: Operation) -> bool {
        matches!(
            operation,
            Operation::VariaxIdentity | Operation::VariaxSlotRead
        )
    }
}

struct Fake<'a> {
    route: RouteClass,
    now: Duration,
    requests: Vec<Vec<u8>>,
    replies: VecDeque<Vec<u8>>,
    cancel_on_read: Option<&'a Cell<bool>>,
}

impl Link for Fake<'_> {
    fn path(&self) -> Path {
        Path::VariaxViaPodxt
    }

    fn route_class(&self) -> RouteClass {
        self.route
    }

    fn write(&mut self, bytes: &[u8]) -> Result<(), String> {
        // This allowlist also rules out writes and reserved flash opcodes.
        assert!(
            bytes == identity::REQUEST
                || (bytes.len() == 9
                    && bytes.starts_with(&HEADER)
                    && bytes[5..7] == [0, 0x44]
                    && (BassSlot::stored(bytes[7]).is_some() || bytes[7] == 0x7f)
                    && bytes[8] == 0xf7)
        );
        self.requests.push(bytes.to_vec());
        Ok(())
    }

    fn read(&mut self, wait: Duration) -> Result<Option<Vec<u8>>, String> {
        self.now += wait;
        let reply = self.replies.pop_front();
        if self.requests.len() > 1
            && let Some(stop) = self.cancel_on_read
        {
            stop.set(true);
        }
        Ok(reply)
    }

    fn elapsed(&self) -> Duration {
        self.now
    }

    fn pause(&mut self, duration: Duration) {
        self.now += duration;
    }
}

fn identity(member: u8) -> Vec<u8> {
    [
        0xf0, 0x7e, 0x7f, 6, 2, 0, 1, 0x0c, 7, 0, member, 0, b'0', b'2', b'0', b'1', 0xf7,
    ]
    .into()
}

fn reply(member: u16, slot: BassSlot) -> Vec<u8> {
    let count = block_words(member).unwrap();
    let mut words = vec![0; count];
    if member == 6 {
        words[1266..1272].fill(0x202020);
        words[count - 1] = 6 * 0x202020;
    }
    BassBlock::from_words(member, slot, words)
        .unwrap()
        .encode_reply()
}

#[test]
fn every_read_has_the_same_read_only_transcript_on_each_route() {
    let single = BassSlot::stored(0x58).unwrap();
    for route in ROUTES {
        for member in [2, 6] {
            for (read, slots) in [
                (Read::Current, vec![BassSlot::CURRENT]),
                (Read::Slot(single), vec![single]),
                (Read::AllSlots, BassSlot::all_stored().collect()),
            ] {
                let replies = std::iter::once(identity(member))
                    .chain(slots.iter().flat_map(|&slot| {
                        reply(u16::from(member), slot)
                            .chunks(128)
                            .map(<[u8]>::to_vec)
                            .collect::<Vec<_>>()
                    }))
                    .collect();
                let mut fake = Fake {
                    route,
                    now: Duration::ZERO,
                    requests: Vec::new(),
                    replies,
                    cancel_on_read: None,
                };
                let mut log = Quiet;
                let mut session = Session::new(&mut fake, &ReadOnly, &mut log);
                let blocks = read_blocks(&mut session, read, || false).unwrap();
                assert_eq!(
                    blocks.iter().map(BassBlock::slot).collect::<Vec<_>>(),
                    slots
                );
                let expected: Vec<Vec<u8>> = std::iter::once(identity::REQUEST.to_vec())
                    .chain(slots.iter().map(|&slot| read_request(slot).to_vec()))
                    .collect();
                assert_eq!(fake.requests, expected, "{route:?}");
            }
        }
    }
}

#[test]
fn failed_and_cancelled_reads_stop_before_the_next_slot() {
    let first = BassSlot::stored(0x40).unwrap();
    for route in ROUTES {
        for (read, slot) in [
            (Read::Current, BassSlot::CURRENT),
            (Read::Slot(first), first),
            (Read::AllSlots, first),
        ] {
            let valid = reply(6, slot);
            let short = valid[..valid.len() - 20].to_vec();
            for (member, payload, cancelled, expected, sent) in [
                (4, None, false, "No model read", 1),
                (6, Some(short.clone()), false, "Incomplete", 2),
                (6, None, false, "No Variax Bass read reply", 2),
                (6, Some(short), true, "cancelled", 2),
            ] {
                let stop = Cell::new(false);
                let mut fake = Fake {
                    route,
                    now: Duration::ZERO,
                    requests: Vec::new(),
                    replies: std::iter::once(identity(member)).chain(payload).collect(),
                    cancel_on_read: cancelled.then_some(&stop),
                };
                let mut log = Quiet;
                let mut session = Session::new(&mut fake, &ReadOnly, &mut log);
                let error = read_blocks(&mut session, read, || stop.get()).unwrap_err();
                assert!(error.contains(expected), "{route:?}, {read:?}: {error}");
                assert_eq!(error.contains(INTERRUPTED), sent == 2);
                let mut requests = vec![identity::REQUEST.to_vec()];
                if sent == 2 {
                    requests.push(read_request(slot).into());
                }
                assert_eq!(fake.requests, requests, "{route:?}, {read:?}");
            }
        }
    }
}

#[test]
fn a_complete_but_invalid_reply_is_read_again_and_never_accepted() {
    let first = BassSlot::stored(0x40).unwrap();
    let valid = reply(6, first);
    let mut bad_checksum = valid.clone();
    bad_checksum[8] = 1;
    // The all-FF block a bass returned for U1 green after a sound change.
    let mut erased = valid.clone();
    let end = erased.len() - 1;
    erased[8..end].fill(0x0f);
    for route in ROUTES {
        for (bad, error) in [
            (vec![&erased], None),
            (vec![&erased, &bad_checksum], None),
            (vec![&bad_checksum; 3], Some("checksum")),
            (vec![&erased; 3], Some("0xFF")),
        ] {
            let attempts = if error.is_some() { 3 } else { bad.len() + 1 };
            let mut fake = Fake {
                route,
                now: Duration::ZERO,
                requests: Vec::new(),
                replies: std::iter::once(identity(6))
                    .chain(bad.into_iter().cloned())
                    .chain(std::iter::once(valid.clone()))
                    .collect(),
                cancel_on_read: None,
            };
            let mut log = Quiet;
            let mut session = Session::new(&mut fake, &ReadOnly, &mut log);
            let result = read_blocks(&mut session, Read::Slot(first), || false);
            match error {
                None => assert_eq!(result.unwrap()[0].encode_reply(), valid),
                Some(expected) => {
                    let error = result.unwrap_err();
                    assert!(error.contains(expected), "{error}");
                    assert!(error.contains(INVALID));
                }
            }
            let mut requests = vec![identity::REQUEST.to_vec()];
            requests.extend(vec![read_request(first).to_vec(); attempts]);
            assert_eq!(fake.requests, requests, "{route:?}");
        }
    }
}
