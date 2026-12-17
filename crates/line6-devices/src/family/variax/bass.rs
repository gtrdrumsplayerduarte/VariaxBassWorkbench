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

/// Opcode 0x44 read request. It never programs or erases flash.
pub fn read_request(slot: BassSlot) -> [u8; 9] {
    [
        HEADER[0], HEADER[1], HEADER[2], HEADER[3], HEADER[4], 0, 0x44, slot.0, 0xf7,
    ]
}

/// One decoded bass model block.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BassBlock {
    pub member: u16,
    pub slot: BassSlot,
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
            .chunks_exact(6)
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
        let (computed, stored) = block.checksum();
        if computed != stored {
            return Err(format!(
                "Variax Bass block checksum {computed:06X} does not match stored {stored:06X}."
            ));
        }
        Ok(block)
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

    /// The stored name on the 705, trailing spaces removed.
    pub fn name(&self) -> Option<String> {
        if self.member != MEMBER_BASS_705 {
            return None;
        }
        let bytes: Vec<u8> = self.words[NAME_WORD_705..NAME_WORD_705 + NAME_CHARS / 3]
            .iter()
            .flat_map(|w| w.to_be_bytes()[1..].to_vec())
            .collect();
        Some(
            bytes
                .iter()
                .map(|&b| char::from(b))
                .collect::<String>()
                .trim_end()
                .to_string(),
        )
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
            .chunks_exact(3)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], 0]))
            .collect();
        Self::from_words(member, slot, words)
    }
}

#[cfg(test)]
mod tests;
