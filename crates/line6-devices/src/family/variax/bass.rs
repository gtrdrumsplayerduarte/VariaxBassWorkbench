//! Variax Bass 700/705 model blocks and the opcode 0x44 slot-read messages
//! (#620). Offline codec only: no session, route or gate is added here.
//!
//! Recorded on a Bass 705 with firmware 2.01 through the Variax USB
//! Interface; see `docs/research/variax-bass.md`. The bass answers with its
//! member number in byte 5 (6 on the 705), where the guitars use 0 or 4, so
//! the guitar reply check does not accept bass replies.

use super::HEADER;
use std::fmt;

/// Identity member of the Variax Bass (700) in the Line 6 material.
pub const MEMBER_BASS_700: u16 = 2;
/// Identity member of the Variax Bass 705, observed on hardware.
pub const MEMBER_BASS_705: u16 = 6;

/// 24-bit words in one model block, including the trailing checksum word.
pub const fn block_words(member: u16) -> Option<usize> {
    match member {
        MEMBER_BASS_705 => Some(1275),
        MEMBER_BASS_700 => Some(1265),
        _ => None,
    }
}

/// Words 1266–1271 on the 705 hold the 18-character name. The 700 block is
/// ten words shorter; its name position is not verified, so it is not read.
const NAME_WORD_705: usize = 1266;
const NAME_CHARS: usize = 18;

/// Slot indices accepted by opcode 0x44 on the bass.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct BassSlot(u8);

impl BassSlot {
    /// The active model in RAM.
    pub const CURRENT: Self = Self(0x7f);
    const FIRST_USER: u8 = 0x40;
    const FIRST_FACTORY: u8 = 0x58;
    const END: u8 = 0x70;

    /// A stored slot: user U1–U12 (0x40–0x57) or factory (0x58–0x6F).
    pub const fn stored(index: u8) -> Option<Self> {
        if index >= Self::FIRST_USER && index < Self::END {
            Some(Self(index))
        } else {
            None
        }
    }

    pub const fn value(self) -> u8 {
        self.0
    }

    pub const fn is_factory(self) -> bool {
        self.0 >= Self::FIRST_FACTORY && self.0 < Self::END
    }

    /// Every stored slot, user first, in index order: the full backup set.
    pub fn all_stored() -> impl Iterator<Item = Self> {
        (Self::FIRST_USER..Self::END).map(Self)
    }

    /// Program-change number that selects this slot on the bass:
    /// user `2·(position−1) + (0 green, 1 red)`, factory `24 + index`.
    pub const fn program(self) -> Option<u8> {
        if self.0 >= Self::FIRST_USER && self.0 < Self::END {
            Some(self.0 - Self::FIRST_USER)
        } else {
            None
        }
    }
}

impl fmt::Display for BassSlot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Some(program) = self.program() else {
            return f.write_str("current");
        };
        let (bank, offset) = if self.is_factory() {
            ('F', program - 24)
        } else {
            ('U', program)
        };
        let colour = if offset % 2 == 0 { "green" } else { "red" };
        write!(f, "{bank}{} {colour}", offset / 2 + 1)
    }
}

/// Opcodes that reach firmware load, flash programming from sector 0 or the
/// erase of every model sector on the bass. No message built by this module
/// may carry one of them (see `docs/research/variax-bass.md`).
pub const FORBIDDEN_OPCODES: [u8; 4] = [0x60, 0x62, 0x63, 0x67];

/// Opcode 0x44 read request. It never programs or erases flash.
pub fn read_request(slot: BassSlot) -> [u8; 9] {
    [
        HEADER[0], HEADER[1], HEADER[2], HEADER[3], HEADER[4], 0, 0x44, slot.0, 0xf7,
    ]
}

/// One decoded bass model block.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BassBlock {
    member: u16,
    slot: BassSlot,
    words: Vec<u32>,
}

impl BassBlock {
    /// Decode an opcode 0x45 reply: `F0 00 01 0C 07 member 45 slot`, six
    /// low-first nibbles per word, `F7`. The checksum must match.
    pub fn decode(member: u16, slot: BassSlot, reply: &[u8]) -> Result<Self, String> {
        let words = block_words(member).ok_or("Not a Variax Bass member.")?;
        let expected = 8 + words * 6 + 1;
        if !reply.starts_with(&HEADER)
            || reply.get(5) != Some(&(member as u8))
            || reply.get(6) != Some(&0x45)
            || reply.last() != Some(&0xf7)
        {
            return Err("Invalid Variax Bass slot reply envelope.".into());
        }
        if reply.len() != expected {
            return Err(format!(
                "Variax Bass slot reply has {} bytes, expected {expected}.",
                reply.len()
            ));
        }
        if reply[7] != slot.0 {
            return Err(format!(
                "Variax Bass slot reply echoed {:02X}, expected {:02X}.",
                reply[7], slot.0
            ));
        }
        let payload = &reply[8..reply.len() - 1];
        if payload.iter().any(|&nibble| nibble > 0x0f) {
            return Err("Variax Bass slot reply contains a non-nibble byte.".into());
        }
        let words = payload
            .as_chunks::<6>()
            .0
            .iter()
            .map(|n| {
                u32::from(n[0])
                    | u32::from(n[1]) << 4
                    | u32::from(n[2]) << 8
                    | u32::from(n[3]) << 12
                    | u32::from(n[4]) << 16
                    | u32::from(n[5]) << 20
            })
            .collect();
        Self::from_words(member, slot, words)
    }

    /// Build a block from words, for example a backup file. The checksum
    /// must match.
    pub fn from_words(member: u16, slot: BassSlot, words: Vec<u32>) -> Result<Self, String> {
        let expected = block_words(member).ok_or("Not a Variax Bass member.")?;
        if words.len() != expected {
            return Err(format!(
                "Variax Bass block has {} words, expected {expected}.",
                words.len()
            ));
        }
        if words.iter().any(|&word| word > 0xff_ffff) {
            return Err("Variax Bass block word exceeds 24 bits.".into());
        }
        let block = Self {
            member,
            slot,
            words,
        };
        if member == MEMBER_BASS_705 {
            let name = block.name_bytes();
            // Control bytes and 0xFF never appear in a stored name; an all-0xFF
            // name is the signature of an erased or misread block. Other
            // Latin-1 bytes are kept: editors may have written them.
            if name.iter().any(|&b| b < 0x20 || b == 0x7f || b == 0xff) {
                return Err("Variax Bass block name contains control or 0xFF bytes.".into());
            }
        }
        let (computed, stored) = block.checksum();
        if computed != stored {
            return Err(format!(
                "Variax Bass block checksum {computed:06X} does not match stored {stored:06X}."
            ));
        }
        Ok(block)
    }

    pub fn member(&self) -> u16 {
        self.member
    }

    pub fn slot(&self) -> BassSlot {
        self.slot
    }

    pub fn words(&self) -> &[u32] {
        &self.words
    }

    /// (computed, stored): the last word holds the low 24 bits of the sum of
    /// all the others.
    pub fn checksum(&self) -> (u32, u32) {
        let (stored, data) = self.words.split_last().expect("block words");
        let computed = data.iter().fold(0u32, |sum, &w| sum.wrapping_add(w)) & 0xff_ffff;
        (computed, *stored)
    }

    fn name_bytes(&self) -> Vec<u8> {
        self.words[NAME_WORD_705..NAME_WORD_705 + NAME_CHARS / 3]
            .iter()
            .flat_map(|w| w.to_be_bytes()[1..].to_vec())
            .collect()
    }

    /// The stored name on the 705 (Latin-1), trailing spaces removed.
    pub fn name(&self) -> Option<String> {
        if self.member != MEMBER_BASS_705 {
            return None;
        }
        Some(
            self.name_bytes()
                .iter()
                .map(|&b| char::from(b))
                .collect::<String>()
                .trim_end()
                .to_string(),
        )
    }

    /// Re-encode as the 0x45 reply the bass sends for this slot. Decoding a
    /// reply and re-encoding it gives the same bytes.
    pub fn encode_reply(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(9 + self.words.len() * 6);
        out.extend_from_slice(&HEADER);
        out.extend_from_slice(&[self.member as u8, 0x45, self.slot.0]);
        for &w in &self.words {
            out.extend((0..6).map(|k| ((w >> (4 * k)) & 0x0f) as u8));
        }
        out.push(0xf7);
        out
    }

    /// Typed access to the words the research page marks confirmed. Only the
    /// 705 layout is confirmed; the 700 returns `None`.
    pub fn confirmed(&self) -> Option<ConfirmedWords<'_>> {
        (self.member == MEMBER_BASS_705).then_some(ConfirmedWords(&self.words))
    }

    /// Backup bytes: three little-endian bytes per word, as the standalone
    /// bass editor stores them.
    pub fn backup_bytes(&self) -> Vec<u8> {
        self.words
            .iter()
            .flat_map(|w| w.to_le_bytes()[..3].to_vec())
            .collect()
    }

    /// Parse backup bytes written by [`Self::backup_bytes`].
    pub fn from_backup_bytes(member: u16, slot: BassSlot, bytes: &[u8]) -> Result<Self, String> {
        if !bytes.len().is_multiple_of(3) {
            return Err("Variax Bass backup length is not a multiple of three bytes.".into());
        }
        let words = bytes
            .as_chunks::<3>()
            .0
            .iter()
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], 0]))
            .collect();
        Self::from_words(member, slot, words)
    }
}

/// The 705 words marked confirmed in `docs/research/variax-bass.md`.
#[derive(Clone, Copy, Debug)]
pub struct ConfirmedWords<'a>(&'a [u32]);

impl ConfirmedWords<'_> {
    /// Word 1: block enables.
    pub fn enables(self) -> u32 {
        self.0[1]
    }

    /// Word 1 bit 0x20: the pickup model is on (cleared = raw piezo).
    pub fn pickup_model_on(self) -> bool {
        self.0[1] & 0x20 != 0
    }

    /// Word 1 bit 0x2000: the fretless/synth block (568–733) is on.
    pub fn fretless_synth_block_on(self) -> bool {
        self.0[1] & 0x2000 != 0
    }

    /// Word 1 bits 0x10, 0x080000 and 0x008000: the octave engine is on.
    pub fn octave_engine_on(self) -> bool {
        self.0[1] & 0x08_8010 == 0x08_8010
    }

    /// Words 5–28 as signed 24-bit fractions of the scale (`0x800000` = 1.0).
    /// A negative state B value reverses its polarity.
    pub fn pickup_position_words(self) -> [i32; 24] {
        std::array::from_fn(|i| signed_24(self.0[5 + i]))
    }

    /// Words 5–16 as (state A, state B) for each of the six string slots;
    /// 17–28 are zero in that layout. Only the two-value layout (low byte of word 4 = 2) is confirmed, so the
    /// one- and four-value layouts some factory blocks use give `None`.
    pub fn pickup_positions(self) -> Option<[(i32, i32); 6]> {
        (self.0[4] & 0xff == 2).then(|| {
            std::array::from_fn(|s| (signed_24(self.0[5 + 2 * s]), signed_24(self.0[6 + 2 * s])))
        })
    }

    /// Words 30–34: pickup aperture per string, shared by both states.
    pub fn aperture(self) -> [u32; 5] {
        std::array::from_fn(|i| self.0[30 + i])
    }

    /// Word 36, low 16 bits: Bass knob value.
    pub fn bass_knob(self) -> u32 {
        self.0[36] & 0xffff
    }

    /// Word 36 bit 0x010000: boost/cut knob mode.
    pub fn boost_cut_knobs(self) -> bool {
        self.0[36] & 0x01_0000 != 0
    }

    /// Words 371–375: per-string gain in the string model.
    pub fn string_gains(self) -> [u32; 5] {
        std::array::from_fn(|i| self.0[371 + i])
    }

    /// Words 563–567: per-string model output level, strings B G D A E.
    pub fn string_levels(self) -> [u32; 5] {
        std::array::from_fn(|i| self.0[563 + i])
    }

    /// Word 734: synth engine on.
    pub fn synth_on(self) -> bool {
        self.0[734] != 0
    }

    /// Words 735 and 736: oscillator A and B waveform (1–4).
    pub fn synth_waveforms(self) -> [u32; 2] {
        [self.0[735], self.0[736]]
    }

    /// Words 737–740: synth response time (string attack on ACOUSTIC).
    pub fn response_time(self) -> [u32; 4] {
        std::array::from_fn(|i| self.0[737 + i])
    }

    /// Words 797–804 and 807–808: octave voice delays in samples; 1 = off.
    pub fn octave_delays(self) -> [u32; 10] {
        std::array::from_fn(|i| self.0[if i < 8 { 797 + i } else { 799 + i }])
    }

    /// Word 1264: stored Treble.
    pub fn treble(self) -> u32 {
        self.0[1264]
    }

    /// Word 1265: stored Blend, 0 neck to 255 bridge.
    pub fn blend(self) -> u32 {
        self.0[1265]
    }
}

/// Sign-extend a 24-bit word.
const fn signed_24(word: u32) -> i32 {
    ((word << 8) as i32) >> 8
}

#[cfg(test)]
mod tests;
