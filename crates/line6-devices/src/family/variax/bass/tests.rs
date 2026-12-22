//! Regression tests for the Variax Bass codec (#620). All blocks are
//! synthetic; no device or captured data is used.

use super::*;

/// A synthetic 705 block: word i = i * 7919 mod 2^24, name "TEST BASS", and a
/// correct checksum.
fn synthetic_words(member: u16) -> Vec<u32> {
    let n = block_words(member).unwrap();
    let mut words: Vec<u32> = (0..n as u32)
        .map(|i| i.wrapping_mul(7919) & 0xff_ffff)
        .collect();
    if member == MEMBER_BASS_705 {
        let name = *b"TEST BASS         ";
        for (k, chunk) in name.chunks(3).enumerate() {
            words[NAME_WORD_705 + k] = u32::from_be_bytes([0, chunk[0], chunk[1], chunk[2]]);
        }
    }
    let sum = words[..n - 1].iter().fold(0u32, |s, &w| s.wrapping_add(w)) & 0xff_ffff;
    words[n - 1] = sum;
    words
}

fn reply(member: u16, slot: u8, words: &[u32]) -> Vec<u8> {
    let mut out = vec![0xf0, 0x00, 0x01, 0x0c, 0x07, member as u8, 0x45, slot];
    for &w in words {
        for k in 0..6 {
            out.push(((w >> (4 * k)) & 0x0f) as u8);
        }
    }
    out.push(0xf7);
    out
}

#[test]
fn read_request_bytes_are_pinned() {
    let u1_green = BassSlot::stored(0x40).unwrap();
    assert_eq!(
        read_request(u1_green),
        [0xf0, 0x00, 0x01, 0x0c, 0x07, 0x00, 0x44, 0x40, 0xf7]
    );
    assert_eq!(
        read_request(BassSlot::CURRENT),
        [0xf0, 0x00, 0x01, 0x0c, 0x07, 0x00, 0x44, 0x7f, 0xf7]
    );
}

#[test]
fn stored_slots_cover_user_and_factory_only() {
    assert_eq!(BassSlot::stored(0x3f), None);
    assert_eq!(BassSlot::stored(0x70), None);
    assert_eq!(BassSlot::stored(0x7f), None);
    let all: Vec<u8> = BassSlot::all_stored().map(BassSlot::value).collect();
    assert_eq!(all.len(), 48);
    assert_eq!(all.first(), Some(&0x40));
    assert_eq!(all.last(), Some(&0x6f));
    assert_eq!(
        BassSlot::all_stored().filter(|s| s.is_factory()).count(),
        24
    );
}

#[test]
fn slot_labels_and_program_numbers_match_the_bass() {
    let cases = [
        (0x40, 0, "U1 green"),
        (0x41, 1, "U1 red"),
        (0x57, 23, "U12 red"),
        (0x58, 24, "F1 green"),
        (0x6f, 47, "F12 red"),
    ];
    for (index, program, label) in cases {
        let slot = BassSlot::stored(index).unwrap();
        assert_eq!(slot.program(), Some(program), "{index:02X}");
        assert_eq!(slot.to_string(), label, "{index:02X}");
    }
    assert_eq!(BassSlot::CURRENT.program(), None);
    assert_eq!(BassSlot::CURRENT.to_string(), "current");
}

#[test]
fn block_sizes_are_pinned() {
    assert_eq!(block_words(MEMBER_BASS_705), Some(1275));
    assert_eq!(block_words(MEMBER_BASS_700), Some(1265));
    assert_eq!(block_words(0), None);
    assert_eq!(block_words(4), None);
}

#[test]
fn reply_decodes_words_checksum_and_name() {
    let words = synthetic_words(MEMBER_BASS_705);
    let slot = BassSlot::stored(0x57).unwrap();
    let block = BassBlock::decode(MEMBER_BASS_705, slot, &reply(6, 0x57, &words)).unwrap();
    assert_eq!(block.member(), MEMBER_BASS_705);
    assert_eq!(block.slot(), slot);
    assert_eq!(block.words(), &words[..]);
    let (computed, stored) = block.checksum();
    assert_eq!(computed, stored);
    assert_eq!(block.name().as_deref(), Some("TEST BASS"));
}

#[test]
fn bass_700_block_decodes_without_a_name() {
    let words = synthetic_words(MEMBER_BASS_700);
    let slot = BassSlot::stored(0x40).unwrap();
    let block = BassBlock::decode(MEMBER_BASS_700, slot, &reply(2, 0x40, &words)).unwrap();
    assert_eq!(block.member(), MEMBER_BASS_700);
    assert_eq!(block.slot(), slot);
    assert_eq!(block.words().len(), 1265);
    assert_eq!(block.name(), None);
}

#[test]
fn guitar_channel_and_wrong_echo_are_rejected() {
    let words = synthetic_words(MEMBER_BASS_705);
    let slot = BassSlot::stored(0x40).unwrap();
    // Guitar replies carry 0 or 4 in byte 5; a bass block must carry its member.
    for channel in [0u16, 4] {
        assert!(BassBlock::decode(MEMBER_BASS_705, slot, &reply(channel, 0x40, &words)).is_err());
    }
    let error = BassBlock::decode(MEMBER_BASS_705, slot, &reply(6, 0x41, &words)).unwrap_err();
    assert!(error.contains("echoed 41"), "{error}");
}

#[test]
fn damaged_replies_are_rejected() {
    let words = synthetic_words(MEMBER_BASS_705);
    let slot = BassSlot::stored(0x40).unwrap();
    let good = reply(6, 0x40, &words);

    let mut short = good.clone();
    short.remove(100);
    assert!(BassBlock::decode(MEMBER_BASS_705, slot, &short).is_err());

    let mut not_nibble = good.clone();
    not_nibble[200] = 0x10;
    assert!(BassBlock::decode(MEMBER_BASS_705, slot, &not_nibble).is_err());

    let mut bad_sum = good.clone();
    bad_sum[8] ^= 0x01;
    let error = BassBlock::decode(MEMBER_BASS_705, slot, &bad_sum).unwrap_err();
    assert!(error.contains("checksum"), "{error}");

    // An all-FF read (seen once when reading right after a program change)
    // must never be accepted as a block.
    let ff = vec![0xff_ffff; 1275];
    assert!(BassBlock::from_words(MEMBER_BASS_705, slot, ff).is_err());
}

#[test]
fn backup_bytes_round_trip_and_are_little_endian() {
    let words = synthetic_words(MEMBER_BASS_705);
    let slot = BassSlot::stored(0x58).unwrap();
    let block = BassBlock::from_words(MEMBER_BASS_705, slot, words.clone()).unwrap();
    let bytes = block.backup_bytes();
    assert_eq!(bytes.len(), 1275 * 3);
    assert_eq!(&bytes[3..6], &words[1].to_le_bytes()[..3]);
    let back = BassBlock::from_backup_bytes(MEMBER_BASS_705, slot, &bytes).unwrap();
    assert_eq!(back, block);
    assert!(
        BassBlock::from_backup_bytes(MEMBER_BASS_705, slot, &bytes[..bytes.len() - 1]).is_err()
    );
}

#[test]
fn non_bass_members_are_refused() {
    let slot = BassSlot::stored(0x40).unwrap();
    assert!(BassBlock::from_words(0, slot, vec![0; 1092]).is_err());
    assert!(BassBlock::decode(4, slot, &[0xf0, 0xf7]).is_err());
}

#[test]
fn reply_re_encodes_byte_for_byte() {
    for (member, channel) in [(MEMBER_BASS_705, 6u16), (MEMBER_BASS_700, 2)] {
        let words = synthetic_words(member);
        let slot = BassSlot::stored(0x45).unwrap();
        let input = reply(channel, 0x45, &words);
        let block = BassBlock::decode(member, slot, &input).unwrap();
        assert_eq!(block.encode_reply(), input);
        let bytes = block.backup_bytes();
        let again = BassBlock::from_backup_bytes(member, slot, &bytes).unwrap();
        assert_eq!(again.backup_bytes(), bytes);
    }
}

fn with_name_word(word: u32) -> Vec<u32> {
    let mut words = synthetic_words(MEMBER_BASS_705);
    words[NAME_WORD_705] = word;
    let n = words.len();
    words[n - 1] = words[..n - 1].iter().fold(0u32, |s, &w| s.wrapping_add(w)) & 0xff_ffff;
    words
}

#[test]
fn latin1_names_are_kept() {
    // "Açã" in Latin-1.
    let words = with_name_word(u32::from_be_bytes([0, b'A', 0xe7, 0xe3]));
    let block = BassBlock::from_words(MEMBER_BASS_705, BassSlot::CURRENT, words).unwrap();
    assert!(block.name().unwrap().starts_with("Açã"));
}

#[test]
fn non_printable_names_are_refused() {
    for word in [0xff_ffff, u32::from_be_bytes([0, b'A', 0x07, b'B'])] {
        let words = with_name_word(word);
        let slot = BassSlot::stored(0x40).unwrap();
        let error = BassBlock::from_words(MEMBER_BASS_705, slot, words).unwrap_err();
        assert!(error.contains("name"), "{error}");
    }
}

#[test]
fn erased_name_is_refused_with_other_words_valid() {
    let mut words = synthetic_words(MEMBER_BASS_705);
    words[NAME_WORD_705] = 0xff_ffff;
    let n = words.len();
    words[n - 1] = words[..n - 1].iter().fold(0u32, |s, &w| s.wrapping_add(w)) & 0xff_ffff;
    let slot = BassSlot::stored(0x40).unwrap();
    let error = BassBlock::from_words(MEMBER_BASS_705, slot, words).unwrap_err();
    assert!(error.contains("name"), "{error}");
}

#[test]
fn confirmed_words_are_read_from_their_positions() {
    let mut words = synthetic_words(MEMBER_BASS_705);
    words[1] = 0x08_8010 | 0x20 | 0x2000;
    words[30..35].copy_from_slice(&[7, 7, 7, 7, 7]);
    words[36] = 0x01_0080;
    words[563..568].copy_from_slice(&[1, 2, 3, 4, 5]);
    words[734] = 1;
    words[735] = 2;
    words[736] = 4;
    words[737..741].copy_from_slice(&[195, 195, 195, 195]);
    for (k, i) in (797..805).chain(807..809).enumerate() {
        words[i] = 600 + k as u32;
    }
    words[1264] = 0x80;
    words[1265] = 0xff;
    words[4] = 2;
    for s in 0..6u32 {
        words[5 + 2 * s as usize] = 0x18_0000 + s;
        words[6 + 2 * s as usize] = 0xf4_0000 - s;
    }
    words[371..376].copy_from_slice(&[11, 12, 13, 14, 15]);
    let n = words.len();
    words[n - 1] = words[..n - 1].iter().fold(0u32, |s, &w| s.wrapping_add(w)) & 0xff_ffff;
    let block = BassBlock::from_words(MEMBER_BASS_705, BassSlot::CURRENT, words).unwrap();
    let c = block.confirmed().unwrap();
    assert!(c.pickup_model_on() && c.fretless_synth_block_on() && c.octave_engine_on());
    assert_eq!(c.aperture(), [7; 5]);
    assert_eq!((c.bass_knob(), c.boost_cut_knobs()), (0x80, true));
    assert_eq!(c.string_levels(), [1, 2, 3, 4, 5]);
    assert!(c.synth_on());
    assert_eq!(c.synth_waveforms(), [2, 4]);
    assert_eq!(c.response_time(), [195; 4]);
    assert_eq!(c.octave_delays(), std::array::from_fn(|k| 600 + k as u32));
    assert_eq!((c.treble(), c.blend()), (0x80, 0xff));
    assert_eq!(c.string_gains(), [11, 12, 13, 14, 15]);
    let positions = c.pickup_positions().unwrap();
    for (s, &(a, b)) in positions.iter().enumerate() {
        assert_eq!(a, 0x18_0000 + s as i32);
        assert_eq!(b, -0x0c_0000 - s as i32);
    }
    let raw = c.pickup_position_words();
    assert_eq!(
        (raw[0], raw[1], raw[11]),
        (0x18_0000, -0x0c_0000, -0x0c_0005)
    );

    let bass_700 = BassBlock::from_words(
        MEMBER_BASS_700,
        BassSlot::CURRENT,
        synthetic_words(MEMBER_BASS_700),
    )
    .unwrap();
    assert!(bass_700.confirmed().is_none());
}

#[test]
fn no_message_carries_a_forbidden_opcode() {
    // The only message this module builds is the 0x44 read. Opcode 0x45 (store)
    // and 0x61 (store active buffer) are not built either.
    let slots = BassSlot::all_stored().chain([BassSlot::CURRENT]);
    for slot in slots {
        let request = read_request(slot);
        assert_eq!(request[6], 0x44);
        assert!(!FORBIDDEN_OPCODES.contains(&request[6]));
        assert!(![0x45, 0x61].contains(&request[6]));
    }
    assert_eq!(FORBIDDEN_OPCODES, [0x60, 0x62, 0x63, 0x67]);
}

#[test]
fn pickup_positions_need_the_two_value_layout() {
    for layout in [0, 1, 4, 0x0102] {
        let mut words = synthetic_words(MEMBER_BASS_705);
        words[4] = layout;
        let n = words.len();
        words[n - 1] = words[..n - 1].iter().fold(0u32, |s, &w| s.wrapping_add(w)) & 0xff_ffff;
        let block = BassBlock::from_words(MEMBER_BASS_705, BassSlot::CURRENT, words).unwrap();
        let c = block.confirmed().unwrap();
        assert_eq!(
            c.pickup_positions().is_some(),
            layout & 0xff == 2,
            "layout {layout:#x}"
        );
        assert_eq!(c.pickup_position_words()[0], signed_24(block.words()[5]));
    }
}

#[test]
fn signed_24_extends_the_sign_bit() {
    assert_eq!(signed_24(0), 0);
    assert_eq!(signed_24(0x7f_ffff), 0x7f_ffff);
    assert_eq!(signed_24(0x80_0000), -0x80_0000);
    assert_eq!(signed_24(0xff_ffff), -1);
}
