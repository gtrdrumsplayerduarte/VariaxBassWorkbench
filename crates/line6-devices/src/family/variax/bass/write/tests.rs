use super::*;
use crate::{
    family::variax::bass::{BassSlot, MEMBER_BASS_700, block_words, read_request},
    gate::GatePolicy,
    identity,
    session::{Quiet, RouteClass},
};
use std::{cell::Cell, collections::VecDeque, rc::Rc};

const ROUTES: [RouteClass; 7] = [
    RouteClass::LinuxVariaxUsbInterface,
    RouteClass::MacVariaxUsbInterface,
    RouteClass::WindowsVariaxUsbInterface,
    RouteClass::LinuxVariaxViaPodxtUsb,
    RouteClass::MacVariaxViaPodxtUsb,
    RouteClass::MacVariaxViaPodxtInterrupt,
    RouteClass::WindowsVariaxViaPodxtUsb,
];

struct Allowed(&'static [Operation]);

impl GatePolicy for Allowed {
    fn allows(&self, operation: Operation) -> bool {
        self.0.contains(&operation)
    }
}

const STORE: Allowed = Allowed(&[
    Operation::VariaxIdentity,
    Operation::VariaxStoreRestore,
    Operation::VariaxSlotRead,
]);
const LIVE: Allowed = Allowed(&[Operation::VariaxIdentity, Operation::VariaxEditBufferWrite]);

/// Joins written packets into messages and answers each with its next reply.
struct Fake {
    route: RouteClass,
    now: Duration,
    pending: Vec<u8>,
    messages: Vec<Vec<u8>>,
    sent_at: Vec<Duration>,
    replies: VecDeque<Option<Vec<u8>>>,
    incoming: VecDeque<Vec<u8>>,
    fail_after: Option<usize>,
    store_started: Rc<Cell<bool>>,
}

impl Fake {
    fn new(route: RouteClass, replies: Vec<Option<Vec<u8>>>) -> Self {
        Self {
            route,
            now: Duration::ZERO,
            pending: Vec::new(),
            messages: Vec::new(),
            sent_at: Vec::new(),
            replies: replies.into(),
            incoming: VecDeque::new(),
            fail_after: None,
            store_started: Rc::default(),
        }
    }
}

impl Link for Fake {
    fn path(&self) -> Path {
        Path::VariaxViaPodxt
    }

    fn route_class(&self) -> RouteClass {
        self.route
    }

    fn write(&mut self, bytes: &[u8]) -> Result<(), String> {
        if bytes != [0xf7]
            && self
                .fail_after
                .is_some_and(|limit| self.pending.len() >= limit)
        {
            return Err("write failed".into());
        }
        self.pending.extend(bytes);
        if self.pending.get(6) == Some(&0x45) {
            self.store_started.set(true);
        }
        if bytes.ends_with(&[0xf7]) {
            self.messages.push(std::mem::take(&mut self.pending));
            self.sent_at.push(self.now);
            if let Some(reply) = self.replies.pop_front().flatten() {
                self.incoming.extend(reply.chunks(128).map(<[u8]>::to_vec));
            }
        }
        Ok(())
    }

    fn read(&mut self, wait: Duration) -> Result<Option<Vec<u8>>, String> {
        let packet = self.incoming.pop_front();
        if packet.is_none() {
            self.now += wait;
        }
        Ok(packet)
    }

    fn elapsed(&self) -> Duration {
        self.now
    }

    fn pause(&mut self, duration: Duration) {
        self.now += duration;
    }
}

fn identity(member: u8, version: &[u8; 4]) -> Option<Vec<u8>> {
    let [a, b, c, d] = *version;
    Some(vec![
        0xf0, 0x7e, 0x7f, 6, 2, 0, 1, 0x0c, 7, 0, member, 0, a, b, c, d, 0xf7,
    ])
}

fn bass() -> Option<Vec<u8>> {
    identity(6, b"0201")
}

fn answer(code: u8) -> Option<Vec<u8>> {
    Some(vec![0xf0, 0, 1, 0x0c, 7, 6, code, 0xf7])
}

fn slot(index: u8) -> BassSlot {
    BassSlot::stored(index).unwrap()
}

fn block_with(member: u16, from: BassSlot, enables: u32) -> BassBlock {
    let count = block_words(member).unwrap();
    let mut words: Vec<u32> = (0..count as u32)
        .map(|word| word.wrapping_mul(7919) & 0xff_ffff)
        .collect();
    words[1] = enables;
    if member == MEMBER_BASS_705 {
        words[1266..1272].fill(0x20_2020);
    }
    words[count - 1] = words[..count - 1]
        .iter()
        .fold(0u32, |sum, &word| sum.wrapping_add(word))
        & 0xff_ffff;
    BassBlock::from_words(member, from, words).unwrap()
}

fn block() -> BassBlock {
    block_with(MEMBER_BASS_705, slot(0x40), 0x20_00a0)
}

/// What the bass sends for `target` once it holds these words.
fn held(target: BassSlot, block: &BassBlock) -> Option<Vec<u8>> {
    Some(
        BassBlock::from_words(MEMBER_BASS_705, target, block.words().to_vec())
            .unwrap()
            .encode_reply(),
    )
}

fn nibbles(words: &[u32]) -> Vec<u8> {
    words
        .iter()
        .flat_map(|word| (0..6).map(move |k| ((word >> (4 * k)) & 0x0f) as u8))
        .collect()
}

fn store(fake: &mut Fake, target: BassSlot, block: &BassBlock) -> Result<(), String> {
    let mut log = Quiet;
    store_block(
        &mut Session::new(fake, &STORE, &mut log),
        target,
        block,
        || false,
    )
}

#[test]
fn a_store_sends_the_whole_block_then_confirms_and_reads_the_slot_back() {
    let block = block();
    let target = slot(0x57);
    let mut expected = vec![0xf0, 0, 1, 0x0c, 7, 0, 0x45, 0x17];
    expected.extend(nibbles(block.words()));
    expected.push(0xf7);
    assert_eq!(expected.len(), 8 + 1275 * 6 + 1);
    let sum = block.words()[..1274]
        .iter()
        .fold(0u32, |sum, &word| sum.wrapping_add(word));
    assert_eq!(expected[7652..7658], nibbles(&[sum & 0xff_ffff]));
    for route in ROUTES {
        let mut fake = Fake::new(route, vec![bass(), answer(0x71), held(target, &block)]);
        store(&mut fake, target, &block).unwrap();
        assert_eq!(
            fake.messages,
            [
                identity::REQUEST.to_vec(),
                expected.clone(),
                read_request(target).to_vec()
            ],
            "{route:?}"
        );
        assert!(fake.sent_at[2] - fake.sent_at[1] >= STORE_SETTLE);
    }
}

#[test]
fn a_store_without_71_or_with_other_data_fails_and_is_not_repeated() {
    let block = block();
    let target = slot(0x40);
    let other = block_with(MEMBER_BASS_705, target, 0x80);
    let from_guitar = Some(vec![0xf0, 0, 1, 0x0c, 7, 0, 0x71, 0xf7]);
    for route in ROUTES {
        for (replies, error, messages) in [
            (vec![answer(0x72)], "Nothing was stored", 2),
            (vec![None], "did not confirm", 2),
            (vec![answer(0x70)], "Unexpected SysEx", 2),
            (vec![from_guitar.clone()], "Unexpected SysEx", 2),
            (
                vec![answer(0x71), held(target, &other)],
                "different data",
                3,
            ),
            (vec![answer(0x71), None], "the check failed", 3),
        ] {
            let mut fake = Fake::new(route, [vec![bass()], replies].concat());
            let result = store(&mut fake, target, &block).unwrap_err();
            assert!(result.contains(error), "{result}");
            assert_eq!(
                result.contains(UNKNOWN),
                messages == 2 && !result.contains("(72)")
            );
            assert_eq!(fake.messages.len(), messages, "{result}");
            assert_eq!(
                fake.messages
                    .iter()
                    .filter(|sent| sent.get(6) == Some(&0x45))
                    .count(),
                1
            );
        }
        let mut fake = Fake::new(route, vec![bass()]);
        fake.fail_after = Some(256);
        let error = store(&mut fake, target, &block).unwrap_err();
        assert!(error.contains("write failed") && error.contains(UNKNOWN));
        assert_eq!(fake.messages.len(), 2, "the open message is terminated");
    }
}

#[test]
fn unsafe_blocks_and_slots_are_refused_before_any_access() {
    let good = block();
    let locked = block_with(
        MEMBER_BASS_705,
        BassSlot::CURRENT,
        0x20_00a0 | LOCKING_ENABLE,
    );
    let bass_700 = block_with(MEMBER_BASS_700, slot(0x40), 0x80);
    for (target, block, expected) in [
        (slot(0x40), &locked, "locks the bass"),
        (slot(0x40), &bass_700, "705"),
        (slot(0x58), &good, "40 through 57"),
        (slot(0x6f), &good, "40 through 57"),
        (BassSlot::CURRENT, &good, "40 through 57"),
    ] {
        let mut fake = Fake::new(ROUTES[0], vec![]);
        let error = store(&mut fake, target, block).unwrap_err();
        assert!(error.contains(expected), "{error}");
        assert!(fake.messages.is_empty());
    }
    for index in 0x40..=0x57 {
        assert_eq!(store_refusal(slot(index), &good), None);
    }
}

#[test]
fn live_edits_send_only_their_own_words() {
    let block = block_with(MEMBER_BASS_705, slot(0x40), 0xef_ffff);
    let words = block.words();
    for route in ROUTES {
        for (part, opcode, payload) in [
            (LivePart::Filters, 0x28, nibbles(&words[1115..=1205])),
            (LivePart::Levels, 0x15, nibbles(&words[562..=567])),
            (LivePart::Enables, 0x40, nibbles(&[0x29_bfff])),
        ] {
            let mut expected = vec![0xf0, 0, 1, 0x0c, 7, 0, opcode];
            expected.extend(payload);
            expected.push(0xf7);
            let request = identity::REQUEST.to_vec();
            let sent = [request.clone(), expected.clone(), request];
            // The bass must still be there after the edit has reached it.
            for after in [bass(), None] {
                let mut fake = Fake::new(route, vec![bass(), None, after.clone()]);
                let mut log = Quiet;
                let mut session = Session::new(&mut fake, &LIVE, &mut log);
                let result = send_live(&mut session, part, &block, || false);
                assert_eq!(fake.messages[..3], sent, "{route:?} {part:?}");
                let on_the_wire = Duration::from_micros(320 * expected.len() as u64);
                assert!(fake.sent_at[2] - fake.sent_at[1] > on_the_wire);
                match after {
                    Some(_) => result.unwrap(),
                    None => assert!(result.unwrap_err().contains("off and on")),
                }
            }
        }
    }
    assert_eq!(LIVE_ENABLES & LOCKING_ENABLE, 0);

    // The active buffer's power-on value names no enables. The other parts of
    // the same read are still the sound's own words.
    let locked = block_with(MEMBER_BASS_705, BassSlot::CURRENT, LOCKING_ENABLE);
    assert!(live_refusal(LivePart::Enables, &locked).is_some());
    assert_eq!(live_refusal(LivePart::Filters, &locked), None);
    assert_eq!(live_refusal(LivePart::Levels, &locked), None);
    let bass_700 = block_with(MEMBER_BASS_700, slot(0x40), 0x80);
    for part in LivePart::ALL {
        assert!(live_refusal(part, &bass_700).is_some());
    }
}

#[test]
fn another_device_or_firmware_or_a_cancelled_write_gets_only_the_identity_request() {
    let block = block();
    let target = slot(0x40);
    type Write = fn(&mut Session<&mut Fake>, &BassBlock, &Cell<bool>) -> Result<(), String>;
    let writes: [(&Allowed, Write); 2] = [
        (&STORE, |session, block, stop| {
            store_block(session, slot(0x40), block, || stop.get())
        }),
        (&LIVE, |session, block, stop| {
            send_live(session, LivePart::Filters, block, || stop.get())
        }),
    ];
    for (policy, write) in writes {
        for (reply, expected) in [
            (identity(4, b"0310"), "Expected a Variax Bass 705"),
            (identity(2, b"0201"), "Expected a Variax Bass 705"),
            (identity(6, b"0200"), "Expected a Variax Bass 705"),
        ] {
            let mut fake = Fake::new(ROUTES[2], vec![reply]);
            let mut log = Quiet;
            let mut session = Session::new(&mut fake, policy, &mut log);
            let error = write(&mut session, &block, &Cell::new(false)).unwrap_err();
            assert!(error.contains(expected), "{error}");
            assert_eq!(fake.messages, [identity::REQUEST.to_vec()]);
        }
        let mut fake = Fake::new(ROUTES[2], vec![bass()]);
        let mut log = Quiet;
        let mut session = Session::new(&mut fake, policy, &mut log);
        assert!(write(&mut session, &block, &Cell::new(true)).is_err());
        assert!(fake.messages.iter().all(|sent| *sent == identity::REQUEST));

        // The read-only policy of the Bass reads never admits a write.
        let mut fake = Fake::new(ROUTES[2], vec![bass()]);
        let read_only = Allowed(&[Operation::VariaxIdentity, Operation::VariaxSlotRead]);
        let mut session = Session::new(&mut fake, &read_only, &mut log);
        assert!(write(&mut session, &block, &Cell::new(false)).is_err());
        assert!(fake.messages.is_empty());
    }
    // A stop request after the store started does not interrupt it.
    let mut fake = Fake::new(ROUTES[2], vec![bass(), answer(0x71), held(target, &block)]);
    let started = fake.store_started.clone();
    let mut log = Quiet;
    let mut session = Session::new(&mut fake, &STORE, &mut log);
    store_block(&mut session, target, &block, || started.get()).unwrap();
    assert!(started.get());
}

/// Firmware 2.01 P:001158: the temporary copy goes to sector `3C + index / 20`
/// with the upper half of the flash selected.
#[test]
fn a_store_reaches_its_own_slot_and_never_uses_a_sound_for_its_copy() {
    for value in 0x40..=0x57 {
        let index = store_index(slot(value));
        assert_eq!(index | 0x40, value);
        let copy = (0x3c + index / 20) | 0x40;
        assert!((0x7c..=0x7d).contains(&copy), "{value:02X}: {copy:02X}");
    }
}
