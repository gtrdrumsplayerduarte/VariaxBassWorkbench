# Variax 300/600 write transactions

The editor and Rig Check integration contract is in [shared Variax procedures](variax-shared-procedures.md).

Offline design and evidence for [#175](https://github.com/guirossibrum/VariaxWorkbench/issues/175)
and [#25](https://github.com/guirossibrum/VariaxWorkbench/issues/25). The
reference is Workbench 1.75 build 121 on the PODxt Live path. The Rust
implementation is in [the Variax family](../../crates/line6-devices/src/family/variax/write.rs).
It accepts a caller-provided link and gate policy. The separate
[Reso-5 test card](../test-cards/reso5-test-card.md) uses only the full edit-buffer
transaction, with its own identity checks, backup verification and G6 policy.

The [Reso-5 slot 50 ladder](../test-cards/reso5-store-test-card.md) uses the same G7
transaction for rename, restore and factory modes. Before a store, it
compares the backup's slot 50 settings with the live settings and checks the
full current buffer against the expected image for that mode. After
confirmation, it verifies the reselected buffer against the firmware-stamped
image. The read-back
uses #234's chunked `0x3C` reads. Spare 62 remains unavailable on the PODxt
Live route. The card covers the two-minute wait and manual checks after a
silent timeout.

## Byte and timing contract

All guitar SysEx commands use the header `F0 00 01 0C 07 00` and end with
`F7`. Workbench's manager sends the six-byte header, payload, and terminator
as separate calls for wrapped commands. The bridge enable/release and
`0x43` full buffer use a single native send call. For each native send call,
the original macOS i386 adapter sends consecutive slices of up to 256 bytes
to its hardware output abstraction. Continuation chunks carry no added bytes.
The lower-level Linux USB packet size and pacing are separate.

| Operation | Outbound bytes and sequence | Response evidence |
| --- | --- | --- |
| Open bridge and MIDI session | PODxt Live `F0 00 01 0C 03 23 01 F7`, then guitar `2A 01`, then wait 100 ms | Original waits for no reply. Device-side acknowledgement or ready indication is unknown. |
| Full edit buffer (G6) | `43`, one 24-bit count (1,092), then all 1,092 words from the 3,276-byte big-endian packed program. Six low-first nibbles per word. The 6,566-byte message is 25 chunks of 256 and one of 166. | Firmware 3.10 sends no reply after a valid full upload. It reloads only after reading the counted words, seeing `F7` and validating the checksum. An interrupted transfer can leave a partly overwritten buffer. Completion time on the rig remains unknown. |
| Live difference (G6) | One `3B` containing contiguous runs of changed words 0–1,090. Each run starts with count then address. Omit the checksum word (1,091) and omit the packet when nothing changed. For either tuning toggle with a known baseline, Workbench 1.75’s `L6VariaxPatchManager.SendDeviceParamChange` calls `L6VariaxMIDITranscoder.EncodeParamChange`. It emits a muted difference when words change and calls `EncodePatch` for one unmuted full upload. The selection depends on the parameter ID in both directions. [#685](https://github.com/guirossibrum/VariaxWorkbench/issues/685) With an unknown baseline, upload the final program using `Edit::Full`. | The firmware 3.10 trace at `P:0x14433` confirms count/start for every run and a `0x71` reply at `P:0x14466` on reaching `F7`, followed by a reload. Rust waits for that reply before sending the next command. Workbench 1.75 waits for no reply. [#181](https://github.com/guirossibrum/VariaxWorkbench/issues/181) |
| Tone position (G6) | Channel-1 `B0 4F vv`, with `vv` calculated by truncating `127 × position` in single precision. | Owner-run reads observed spontaneous tone-knob CC 79. Echo or application of an incoming CC 79 remains unknown. |
| DSP bypass | `4C 01` at start of the stored patch block, `4C 00` when it ends. The normal real-time edit path leaves DSP processing active and sends DSP on when closing. | Original waits for no reply. Static trace: the guitar stores the byte unmasked and sends nothing back. A nonzero byte selects the short mix, which stores scaled sums. The flag stays set until a later byte 0 or the reset entry. Session off and program change leave it unchanged. A queued `4C 00` is not applied while a flash poll has not returned. Another gate term can keep the short mix after the flag is 0. Listening level was not measured. |
| Store a slot (G7) | Send `43`, wait 100 ms, send `61` and flash index `bank × 5 + (4 − slot)`. Banks and slots are zero-based. | Original checks the first SysEx within its 15 s wait for an eight-byte `0x71` reply. Rust validates the envelope and skips the three known notices within the same deadline. Other messages leave the slot state unknown. The reply provides no slot identifier or DSP data. Timeout, wrong reply, or transport error after the store may leave the slot changed. |
| Rename bank (G7) with readback (G5) | Program change to the bank's switch position zero using the existing preset mapping, wait 200 ms, send `6C` and 18 zero-padded ASCII bytes, wait 700 ms. Send `6D` to read the selected bank. | Original uses a 1 s reply wait for `6D` and reads the 18 name bytes from offset 7 of a reply at least 26 bytes long. It waits for no `6C` acknowledgement. Rust compares the name and bounds the read to one second total. The bank-select Program Change's echo and a name's persistence after power loss remain unknown. |
| Bank name, then a model (Variax 500) | `6C` as above and 700 ms, then `6D` and a wait of up to 15 s for the matching name, then the store. After the upload, any SysEx already received stops the operation before `61`. | Departs from Workbench 1.75, which sends the upload after its fixed pause. On a contributor's Variax 500 (3.10) that upload caused `74`, and after a Sync of both the selected slot held an exact copy of the bank's first sound. The likely cause is that the guitar was still writing the name after 700 ms. A name or a model on its own keeps the original sequence. |
| Close | DSP on, guitar `2A 00`, then PODxt Live `F0 00 01 0C 03 23 00 F7`. | Original close sends DSP on and bridge release. Rust additionally closes its bounded guitar MIDI session using the existing read-path command. The standalone owner release check observed no display change or acknowledgement on its tested route. |

The original also recognizes asynchronous clip (`0x28`), DSP overload
(`0x4D`) and MIDI queue overflow (`0x74`) notifications. Rust logs and skips these only in a Variax SysEx envelope.
Their occurrence and ordering on the rig during stores remain unknown.

Workbench can truncate names during compilation. Rust rejects a source name
longer than 18 bytes or containing characters outside printable ASCII. It
also checks the compiled name field at offset 2,553, space padding for model
names, and both sums against the checksum at word 1,091 before opening a
write transaction. The original host sums words 0–1,088. Firmware 3.10
sums words 0–1,090. Both use the low 24 bits. Words 1,089 and 1,090 are
accepted when their sum is zero modulo 2²⁴.

The [#181 trace](../research/firmware-variax-dispatch.md#0x3b-at-p0x14433) confirms
that the receiver reads count/start even for a run ending at word 1,090.
Rust therefore uses count/start for every run. Workbench reverses those
two fields for a run ending at word 1,090, which puts data at the wrong
addresses or leaves the parser waiting. Ordinary runs retain their
Workbench bytes. Both difference forms require a previous program in the
Rust API. An unknown baseline uses one `0x43` upload of the final program.

The stored-name and tone domain limits apply to the transaction input. The
library's bank-name read alone emits no Program Change.

## Transaction and failure boundaries

- A live adapter must identify the approved target and its version before
  sending write traffic. Initial validation is scoped to Variax 600 firmware
  3.10 through PODxt Live 3.01. The format, firmware and route of other
  families or versions require independent evidence. The library's path
  and gate check precede its first send.
- The application call site must put discovery and the complete transaction
  behind `run_if_unlocked` and the appropriate gate. A G6 transaction owns
  the bridge, session, edit commands and cleanup. G7 owns those steps when
  they are part of a store or bank rename. The rename also requires the
  G5 bank-name read for verification. Both transactions use a caller-opened
  link. Use one exclusive conversation with a known reply
  stream. A session that allows live edits checks for queued MIDI data
  before a difference, before opening a store, and again before `0x61`.
  The dedicated G7-only procedure supplies its own exclusive reply stream.
  A store reply carries no identifier, so reopen the link after an
  ambiguous difference exchange before making another write.
- Before G7, verify the G5 backup and confirm the target and approved
  restoration procedure. A Variax backup from the guitar contains metadata
  words 851–914. A restored DSP program would be regenerated from the
  settings. The original Workbench parity decision and measured-bound work
  continue in [#179](https://github.com/guirossibrum/VariaxWorkbench/issues/179).
- Check cancellation before each edit chunk and before sending `0x61`.
  After sending `0x61`, complete the reply wait and never resend on an
  ambiguous result. After a partial SysEx, attempt `F7` before cleanup.
  After attempting a `0x3B` transfer, finish its one-second reply wait
  even if cancellation or a write error required a recovery `F7`.
  A missing or unexpected reply stops the edit sequence.
  Always attempt DSP on, session off and bridge release in order, even if
  a previous step failed. Report cleanup errors separately from the
  original error. Losing the transport can prevent successful cleanup.
- A bank rename selects a stored preset and changes the active model. A
  successful readback verifies the name in the current bank conversation.
  The bounded transaction does not reselect the prior preset or reconcile
  unsaved edits. The caller of a future live rename must account for the
  selection and edit state. A bank-name write commits its name table
  before the trailer is checked and does not use the spare. The dispatch
  findings record that window's pin state.
- Metadata readback can confirm name and settings, and a listening check
  can test the result on the rig. Neither verifies the full DSP program
  byte for byte. A store acknowledgement alone cannot verify the result
  or prove recovery.

The [receiver replay](../research/receiver-simulation.md#workbench-application-write-transcript-replay)
checks the #175 host command shapes and rejection cases for #25. Session on/off
runs through virtual control. Application write handlers remain outside the
updater receiver, including store acknowledgement and flash recovery. The
separate bounded replay in the Variax write tests projects the #181
`0x3B` and `0x43` handlers onto an in-memory buffer. It compares the
legacy terminal and unknown-baseline frames with the corrected frames.

## Offline reproduction

From this worktree, use the local artifact root from
[the factory comparison](../research/factory-program-parity.md#reproduction). The
harness uses the same 60 models and renders both normal and muted
programs with standard Rust and the original Java/native coefficient path.

```sh
CARGO_TARGET_DIR=target/reference cargo build --offline --locked \
  --no-default-features --bin variax-workbench --bin variax-firmware-inspect
"$artifact_root/.tools/python/bin/python" scripts/verify_variax_write.py \
  --artifact-root "$artifact_root" \
  --archive "$artifact_root/vendor/installers/Variax300_3.10.vxf" \
  --extractor target/reference/debug/variax-firmware-inspect \
  --host target/reference/debug/variax-workbench
cargo test --offline --all-features --manifest-path crates/line6-devices/Cargo.toml
```

The Java recorder runs original `L6VariaxDevice`,
`L6VariaxMIDITranscoder`, `L6VariaxPatchManager` and `L6MIDIManager`
methods, with hardware constructors bypassed and synthetic acknowledgements.
The macOS i386 native adapter's size setter and send path run under Unicorn
to record actual native chunk boundaries at the hardware-output call.
Explicit wait events are recorded on a virtual clock. No USB, MIDI or
audio interface opens. Linux USB endpoint framing and device-side timing,
application, storage and recovery remain unverified. Real device
confirmation belongs to the separate hardware steps beginning with
[#176](https://github.com/guirossibrum/VariaxWorkbench/issues/176).
