# Variax Bass 700/705: protocol and model-block word map

Research for [#620](https://github.com/guirossibrum/VariaxWorkbench/issues/620).
The protocol evidence below comes from one Variax
Bass 705 with firmware 2.01, through the Variax USB Interface, by a community
contributor. The firmware archive and its disassembly stay local and are not
committed. The standalone editor, the full lab notebook and the listening-test
scripts are public at
[gtrdrumsplayerduarte/Variax-Bass-Workbench](https://github.com/gtrdrumsplayerduarte/Variax-Bass-Workbench)
(MIT). That is a separate project: this repository has not reviewed or
endorsed it, and it can write to the bass. The guitar pages, mainly
[firmware-variax-dispatch.md](firmware-variax-dispatch.md) and the
[DSP word map](../reference/dsp-word-map.md), were the starting reference.

Labels: **confirmed** = observed on the bass; for sound, heard in a blind test
whose hidden unchanged control sounded identical. **Code** = static reading of
the 2.01 firmware only. **Hypothesis** = not tested.

## Identity and transport

| Item | Value | Status |
| --- | --- | --- |
| Identity | family `0x0007`, member `0x0006` (705), ASCII version `0201` | confirmed |
| Bass 700 | member `0x0002` in Line 6 material; firmware 2.05 has the same dispatch table | code |
| Link | Variax USB Interface `0E41:534D`, interface 0 alt 1, OUT `0x01`, IN `0x82`, 32-byte packets of raw MIDI | confirmed |
| Session | `F0 00 01 0C 07 00 2A 01 F7`, then knob CCs `B0 4D/4E/4F` (Blend, Treble, Bass) | confirmed |
| Program change | `C0 nn`; user slots `nn = 2·(position − 1) + (0 green / 1 red)`, factory `24 + index` | confirmed |

All SysEx use the header `F0 00 01 0C 07 00`. A 24-bit word travels as six
nibbles, low nibble first, as on the guitars.

## SysEx dispatch (2.01, P:013C0B)

Opcodes present: `6A 6B 6D 4E 2A 16 37 2E 2F 40 41 28 15 4C 1D 1E 67 60 63 61 62 44 45 69`.
There is **no `0x43`** full edit-buffer upload and no `0x3B` difference
message. `0x16` is an empty handler.

| Op | Payload | Effect | Status |
| --- | --- | --- | --- |
| `44 idx` | – | Read. `7F` = active buffer, `40–57` = U1–U12, `58–6F` = factory. Reply `45 idx` + 1275 words | confirmed |
| `45 idx` | 1275 words | Writes the active buffer; with a correct checksum stores slot `idx` (send `00`–`17`, see below) and replies `71`, otherwise replies `72` without storing. The bass then reloads the current program from flash | confirmed |
| `28` | words 1115–1205 | Both pickup filters, RAM only | confirmed |
| `15` | words 562–567 | Per-string model levels, RAM only | confirmed |
| `40` | word 1 masked with `0x29BFFF` | Block enables, RAM only | confirmed |
| `2E`, `2F`, `37` | one word | Blend, Treble, Bass knob, RAM only | code |
| `4C` | words 809–811 | RAM only, clamped by P:000ECC. Unlike the guitars, **not** a DSP bypass | code |
| `1D` / `1E` | 6 words | Write / read a name area at Y:1356F | code |
| `61 idx` | – | Stores the active buffer | code, not sent |
| `60`, `62`, `63`, `67` | – | Firmware load, flash programming from sector 0, erase of sectors 0x3F–0x7F | never sent |

### Store path (`45` → P:001158)

**Send index `00`–`17`, never `40`–`57`.** The temporary copy goes to sector
`3C + idx / 20` with PE4 set (P:001163–P:00117E). The bass saves its own sounds
with `00`–`17`, which puts the copy in the free sectors `7C` and `7D`. With
`50`–`57` the copy goes to sector `40`, which is U1 green, and the store ends by
erasing it (code). On a Bass 705, U1 green read all `FF` after stores to `57`
(confirmed). PE4 makes `17` and `57` the same slot; a `44 04` read has shown the
same mapping (confirmed). Stores sent as `17` changed U12 red and left U1 green
intact (confirmed). The 700 has the same code at P:00112F.

With PE4 set, the store programs a temporary copy, writes a marker, erases the
slot's sector, programs the slot and erases the copy again: about one second.
A power cut in that window can leave the slot erased; the bass is powered
through the VDI cable. Whether the copy is restored at boot is unknown (on the
guitars it is not, see [firmware-variax-dispatch.md](firmware-variax-dispatch.md#the-spare-is-not-a-recovery-copy)).
The flash work happens before the trailing `F7` is checked, but only after the
checksum matched, so a damaged message is refused with `72`. **Code** for the
order; the `71`/`72` replies are confirmed.

Word 1 bit `0x100000` must never be stored. On a Bass 705 a stored block with
that bit stopped the knobs, the model selector and SysEx until a power cycle
(confirmed). The firmware writes this value to word 1 of the active buffer at
power-on and replaces it when a sound is loaded (code: P:001E89 → P:002562),
and one active-buffer read held it.

### Live edits

`28`, `15` and `40` change the sound at once, `44 7F` shows the new values, the
stored slot does not change and a program change restores the sound
(confirmed). The bass sends no reply, and a message cut before its last word
leaves it waiting: it stops answering until a power cycle (confirmed). They do not update the checksum word,
but saving on the bass recomputes it and stores whatever is in RAM (code).
`45` is not a live edit: with a wrong checksum the sound is heard for about a
second before the bass reloads the current program (confirmed). No RAM-only
command is known for the pickup positions (words 5–28).

### Read path (`44` → P:013EEA)

The read sets PE4 and sends through a 64-entry transmit ring that busy-waits
when full (P:001514), the same trap as on the guitars. A host that stops
reading mid-reply can leave PE4 set. The string-gain calibration done with the
bass's buttons writes lower-half sector 04 through P:0139A3 without clearing
PE4, so a power cycle is advisable after an interrupted read. **Code.**

## Workbench read-only testing

[#694](https://github.com/guirossibrum/VariaxWorkbench/issues/694) adds three
read paths under the [compiled switches](../switch-state.md). On Home, select
an action below the detected bass, then choose a fresh JSON filename. The CLI
offers the same actions with explicit consent.

```sh
variax-workbench device bass-read-current current.json --yes
variax-workbench device bass-read-slot 40 slot-40.json --yes
variax-workbench device bass-read-all stored-models.json --yes
```

Add `--unit ID` when several attachments match. The JSON capture carries
a version and a list of blocks, each with the identity member, numeric slot
index and complete decoded words, including the checksum word. An all-slot
capture contains 48 blocks in index order. The capture is published after
successful reads and checked release. Existing files are preserved.

The same read exchange runs on standalone Variax USB Interface and PODxt
Live VDI routes on Linux, macOS and Windows. The app verifies the bass
identity before a read and stops on an incomplete reply, timeout or
cancellation. A Bass 705 can answer with a complete but wrong block shortly
after power-on or a sound change, for example an all-FF U1 green. The app
discards such a reply and repeats that read up to twice, 500 ms apart; it
never saves a block that fails its checks. Three invalid replies in a row can
also mean a damaged slot, which has to be restored from a backup. If a reply is interrupted, switch the bass off and on
before trying again. The CLI and app-window reads passed on a Bass 705
with firmware 2.01 (#620, #721); the repeated read after an invalid reply is
covered by offline tests only. The Bass 700 name position remains unverified.

## Workbench writes

[#723](https://github.com/guirossibrum/VariaxWorkbench/issues/723) adds a
slot store and three live edits. Their [compiled switches](../switch-state.md)
are closed, so shipped builds send nothing. They take their words from a JSON
capture written by the reads above.

```sh
variax-workbench device bass-store 57 slot-57.json --yes --confirm
variax-workbench device bass-store 57 stored-models.json --from 58 --yes --confirm
variax-workbench device bass-live-edit filters slot-40.json --yes --confirm
```

Both verify a Bass 705 with firmware 2.01 on the same link first. A store
accepts slots `40`–`57` and a complete block with a matching checksum, and
refuses word 1 bit `0x100000`. It sends one `45`, waits up to 15 seconds for
`71` and compares the slot read back word for word. A `72`, a missing reply or
different data is a failure, and the store is never repeated. Once the message
starts it cannot be cancelled. `bass-live-edit` sends `filters` (`28`),
`levels` (`15`) or `enables` (`40`). `enables` also refuses a capture that
holds the power-on value of word 1. `2E`, `2F`, `37` and `4C` are not used.

On 2 January 2027 a contributor's Bass 705 passed the full run on Windows with
the Variax USB Interface: a repaired U1 green, two stores in U12 red, and all 48
slots equal to the backup afterwards (confirmed). Each live edit changed only
its own words in the active buffer, and a program change restored them. A large
level change was heard and then undone by a program change (confirmed). The
filter and enable changes in the run were too small to hear. The
[test card](../test-cards/variax-bass-write-test-card.md) covers the run.

On Windows, the Variax USB Interface sometimes stalls its input in the middle of
a reply (`USB read: Pipe error`), and the bass sometimes misses the first
identity request on a new link. The Workbench clears the stall, reads until the
bass is silent and repeats the same read, at most three reads in all. It sends a
missed identity request once more. Writes are never repeated.

## Model block

1275 words on the 705 (confirmed). 1265 on the 700 (code: read from the 2.05
firmware's slot routines, never seen on a 700). The last word = sum of the others
mod 2^24. Name: 18 characters in words 1266–1271, three bytes per word,
big-endian. "Float pair" = (exponent, mantissa), value =
mantissa / 2^23 × 2^(exponent − 0x80).

Factory index: 0/1 VINJ, 2/3 MODJ, 4/5 PREBASS, 6/7 MANTA, 8/9 CLANG,
10/11 HOLLOW, 12/13 THUMP, 14/15 MODERN, 16/17 ALCHEMY, 18/19 8&12,
20/21 ACOUSTIC, 22/23 SYNTH (green/red).

| Words | Meaning | Status |
| --- | --- | --- |
| 1 | Block enables (table below) | confirmed |
| 5–28 | Pickup positions per string as (state A, state B) fractions of the scale; a negative B value reverses its polarity | confirmed |
| 30–34 | Pickup aperture 1–11 per string, shared by both states | confirmed |
| 36 | Bass knob value in the low 16 bits; bit `0x010000` = boost/cut knob mode | confirmed |
| 37–165 | Tone-knob tables. 48–155 are six 9-point float-pair tables that seem to follow the volume knob, not the treble knob; 157–165 boost/cut table. The knob response is mostly in code | confirmed |
| 166–234, 1035–1088 | Body. 172 and −173 always sum to 0.5 (dry/wet pair); neutral = 167: 0, 172: `0x400000`, 173: 0, 1035–1088: 0 | confirmed |
| 235–531, 950–1034 | Strings. 387–531 = string EQ (29 sections × 5 coefficients) and holds flatwound; 371–375 = per-string gain | confirmed |
| 563–567 | Per-string model output level (B G D A E) | confirmed |
| 568–733 | Fretless/synth block, enabled by bit `0x2000` | confirmed |
| 638–655, 680–733 | Bass knob → synth resonance (GREEN) and filter-sweep speed (RED, three 9-point float-pair tables) | confirmed |
| 656–679 | Synth touch response per string and oscillator (float pairs) | confirmed |
| 734–736 | Synth engine on; oscillator A/B waveform 1–4 | confirmed |
| 737–740 | Synth response time (lower = faster; 0 and 1 act as default). On ACOUSTIC: string attack | confirmed |
| 797–804, 807–808 | Octave voice delays in samples, pairs per string; 1 = voice off | confirmed |
| 892–907, 928–931 | Octave engine dry and voice levels | confirmed |
| 789–796, 805–806, 1089–1115 | No audible effect | confirmed |
| 1116–1160, 1161–1205 | Pickup filter of state A / B: three rows of 9 columns plus 9 float pairs; row 2 moves the pickup resonance | confirmed |
| 1264, 1265 | Stored Treble and Blend | confirmed |

### Word 1

| Bit cleared | Result |
| --- | --- |
| `0x01`, `0x800` | Silence |
| `0x04` | Deeper bass |
| `0x08` | Passive-like knobs |
| `0x20` | Pickup model off: raw piezo |
| `0x80` | Feedback; never clear |
| `0x100`, `0x200` | Piezo compensation EQ and EQ |
| `0x200000` | Slower response on ACOUSTIC |

Setting `0x10 | 0x080000 | 0x008000` and clearing `0x08` and `0x04` turns the
octave engine on in any model.

## Fixed in firmware

The octave interval, the synth oscillator pitch, most of the Treble and Bass
knob response, a per-state pickup aperture and the synth pitch-detection delay
are not reachable from a model block.
