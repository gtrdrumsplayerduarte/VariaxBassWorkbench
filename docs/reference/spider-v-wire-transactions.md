# Spider V wire transactions and timing

Research for [#542](https://github.com/guirossibrum/VariaxWorkbench/issues/542).
Addresses, image hashes, and the published command catalog stay in the
[static trace](../research/spider-v30-static-trace.md),
[inventory](../research/spider-v30-inventory.md),
[preset format](../research/spider-v30-preset-format.md),
[amp control](../research/spider-v30-amp-control.md), and
[tab plan](../research/spider-v30-tab-plan.md). This page is the living
comparison of the two Remote 2.01 hosts. It adds no command and no gate
constant. No device was opened and no vendor image was executed. V30
stays distinct from V60 and the other Spider V units.

The [identity card](../test-cards/spider-v30-identity-test-card.md) is a
pending draft. It is not an owner run.

## Identity

The static trace records one inquiry, `f0 7e 7f 06 01 f7`, two receive
windows, a masked family field, mode text at reply byte 22, and failure
`0xffffdb46`. This checkout re-read both identity routines. The
second-window predicate below is the part an independent re-review has
checked on both images. There is no second inquiry. This send is not
the Parker envelope.

The send and the read use a port object other than the Parker
multiplexor in the static trace.

| Host | Routine | Port field | Send slot | Read slot |
| --- | --- | --- | --- | --- |
| Windows | `0x10056070` | `this+0xa8` | `+0x40` | `+0x4c` |
| macOS | `0x1000fd086` | `this+0x128` | `+0x98` | `+0xb0` |

Each window sleeps before every read, including the first. A miss
retries. Exhaustion returns `0xffffdb46` and does not send again.
That result is stored at Windows `0x100569b9` and macOS `0x1000fd169`.

| Window | Attempts | Sleep before each read | Requested length | Accept |
| --- | --- | --- | --- | --- |
| 1 | 2 | 200 ms | 20 | length exactly 17 |
| 2 | 10 | 100 ms | 128 | length at least 12 |

Window 1 accepts byte 1 = `7e` and bytes 3–7 = `06 02 00 01 0c`.
Window 2 accepts bytes 1–3 = `00 01 0c` and bytes 8–9 = `06 02`.
The loops leave the first byte and the last byte unchecked.

Window 2 byte 4 equals the low seven bits of the family field already
stored for the selected product. Windows reads the byte at object
offset `0x12`. macOS reads the 16-bit value at object offset `0x1e`.
Product selection writes the logical product at Windows offset `0x10`
(routine `0x10055150`) and macOS offset `0x1c` (routine `0x1000fb6a8`)
before this compare. For every product `0x220000` through `0x220005`
the visible family value is `0x22`. The routines compare the stored
field. An immediate compare with `0x22` belongs only to the private
header model. Byte 4 does not separate V30 from V60. Subtype byte 5
does.

## Mode

Both hosts read the mode text at reply byte 22. Windows enters that
compare at `0x100568c1`. macOS enters it at `0x1000fd938`. The first
literal stores state 1 (normal mode). The second literal stores state
3 (updater mode). Any other text stores neither state. Windows keeps
the state at object offset `0xec`. macOS keeps it at object offset
`0x1a0`. The literals sit at Windows `0x101736bc` and `0x101736c4`,
and at macOS `0x10031bcc1` and `0x10031bcc6`. A state-1 match then
measures a version string. Its bounds remain open. A reply that ends
before byte 22 leaves mode unvalidated. The later class `0x7c` query
in the static trace stays out of the identity draft.

## Subtype

This checkout read six product stores in each identity switch. Index
0 stores `0x220000`, and each following index stores the next product
through index 5. A subtype above 5 skips the store and still reaches
the mode probe. That index-to-product reading is not independently
verified. The tables to re-check are Windows `0x100569d4` and macOS
`0x1000fdd68`.

PID pairing stays the inventory. V30 is `0e41:5068` with product
`0x220000`. V60 is the next PID with product `0x220001`. Indexes 2–5
stay among the other family members until this reading is verified.
The draft accepts only subtype 0 together with the V30 PID and
product. Built-in wireless stays outside the V30 profile on the
updater predicate already recorded in the static trace.

## Routes

Windows identity uses the WinMM path in the next section. The driver
INF registers audio and MIDI categories and does not name an endpoint
address. Linux has no host image in the pinned set. After identity,
Windows still builds the Parker port recorded in the static trace.
Editor, librarian, and echo remain diagnostic names. Their port
numbers are open.

## Windows identity transport

File `APIV3EngineDLL.dll` from Spider V Remote 2.01, SHA-256
`a46c6161d7e2a8ef4f73ecb5ad277ad1a87d7c82ca13ea4a36b210f9d34f5edf`,
image base `0x10000000`. Locations below are virtual addresses in
that image.

The port at Windows `this+0xa8` is an `L6SystemMidiMsgPort`.
Constructor `0x10059bd0` writes vtable `0x1017394c`. The install
immediately before Parker construction stores it at `0x10054a3f`.
This is not the Parker multiplexor. The same install calls scan
slot `+0x38` (`0x10068890`) up to 25 times, sleeping 1 s between
tries.

The scan calls `midiInGetNumDevs` and `midiInGetDevCapsW`. A nonzero
result from `0x100687c0` selects the device. The input match stores
an `L6MIDIInPortMME` (vtable `0x10174d70`) at port `+0x64`. The
output match stores an `L6MIDIOutPortMME` (vtable `0x10174dc8`) at
port `+0xa0`. Connect method `0x10059fa0` (vtable `+0x4`) calls
`0x1005a5e0` (vtable `+0x58`) at `0x1005a089`. That opens the
in-port, starts input, and opens the out-port. On success,
`0x1005a13f` sets the byte at port `+0x14` that send requires. The
install does not call this connect method. This pass does not name
the device method that does.

Send slot `+0x40` (`0x1005a3c0`) calls virtual `+0x14` on the object
at port `+0xa0`. That out-port method begins at `0x10067f50` and
calls `midiOutLongMsg` at `0x1006803a` after the header is prepared.
Read slot `+0x4c` (`0x1005a360`) waits on the mutex at port `+0x70`,
copies the buffer at port `+0x74` through `0x10053420`, and releases
the mutex.

The only `midiInOpen` is at `0x10067878`, inside in-port open
`0x10067850`. It passes callback flag `0x30000`, callback
`0x10067990`, the in-port as the instance, and the WinMM device
index at in-port `+0x8`. The callback forwards to in-port
`0x100679b0`. Message `0x3c4` calls virtual `+0x4` on the observer
at in-port `+0x4`, then requeues the header with `midiInAddBuffer`.
The open passes port `+0x58` as that observer. Vtable `0x101739b0`
slot `+0x4` is `0x1005a4c0`, which locks the same mutex and writes
the same buffer through `0x10053310`. That routine stores the
received bytes and treats `0xF7` as the end of a SysEx message.

`InterposerRegisterCallback` at `0x10063577` and
`libusb_control_transfer` at `0x1005304e` are in this image and are
not on this chain.

### Endpoint mapping

Separate from the route above. `midiInOpen` and the out-port open
(`midiOutOpen` at `0x10067e8f`) take a WinMM device index chosen by
the scan. Neither call carries an interface number or an endpoint
address. This user-mode chain does not enter the kernel driver. A
descriptor read or one capture would bind that index to an endpoint.

## Operation matrix

Direction is host to device unless a row says otherwise. Librarian
and edit bodies are the bytes before the Parker envelope described in
the static trace. Port, sequence, and fragment are chosen at runtime,
so those frames are not byte-complete. The command bytes and waits
are that catalog, compared here once. Values are little-endian. One
librarian transaction is in flight. Reply matching is queue order and
response class 1 in the Windows receiver from the static trace. That
receiver shows no echo of the opcode or the slot.

| Operation | Framing | Match, timing, failure | Evidence still required |
| --- | --- | --- | --- |
| Identity | Six-byte inquiry. Device to host in two windows. | The predicate above. Failure `0xffffdb46`. No resend. | USB endpoint. The Windows port class is in the transport section. |
| Mode | No extra request. Text at reply byte 22. | State 1, state 3, or neither. | A captured reply that shows where the version string ends. |
| Current buffer | Read `0x0b`, index `ff ff ff ff`. | Windows waits 15 s. macOS waits 1 s. Timeout `0xffffffe4`. Completion length drops a four-byte status. | One authentic V30 buffer. Body layout stays in the preset-format note. The packaged seed is product `0x220002`. |
| Numbered read | Read `0x0b` and one 32-bit index. | Same waits as the current-buffer read. | Whether the amp changes its active preset. |
| Listing | No listing command in the librarian catalog. Windows navigation covers indexes 0–127. | A per-slot select uses the navigation route. | The V30 slot count, and a caller that lists without `0x0d`. |
| Select | Command `0x0d` and one 32-bit index. | Both hosts wait 15 s. Timeout `0xffffffe4`. | Active preset before and after one select. |
| Edit | The Drive path in the amp-control note: command `0x0a`, 16-byte body. | The ordinary path does not wait. Reply-wait entries exist. Their timeout is unstated. | Effective V30 symbol indexes, one observed frame, and the scaling. |
| Store | Flag 0 sends `0x0c`. Flag 1 sends `0x0f`, then the index and the next dword. | Both wait 15 s. macOS then sleeps 300 ms. Windows success waits 500 ms and reloads. Timeout `0xffffffe4`. No resend. | A flag above 1 stays `0x0f` on Windows and is `0x0c` plus three times the flag on macOS. Wire success is separate from a durable store. A read-back capture is required. |
| Rename | Numbered read, a local name change, and a numbered store. Name limits stay in the preset-format note. | The store row. | A separate rename command was not found. |
| Reorder | UI and export entry points only. | None traced. | An inner command, an index list, and an acknowledgement, or a recorded absence in the librarian dispatcher. |
| Tuner | Notification names in the static trace. | None traced. | A V30 command byte. Metronome, drums, and looper have no V30 command in these images. |

Parker timing beyond the static-trace envelope: both senders skip the
5 ms inter-piece wait when the piece count is 1. Windows also skips
that wait on the last piece.

## Numbered stored read

The device effect is open. Windows navigation `0x1006c040` calls
select `0x1009c8d0` and then the current-buffer read `0x1009c6a0`.
On that route the host changes the setup it inspects. Cache reader
`0x10085d50` distinguishes the current-buffer index from a numbered
index. The slice read in this checkout does not call select.

Still required: the macOS numbered-read caller, Windows rename branch
`0x1007e760` followed to the queued bytes, and a later owner capture
of the active preset before and after one numbered `0x0b` with no
select in that run. This page does not authorize that capture. The
identity draft sends no numbered read.

## Outside this comparison

Firmware install, reset, and DFU stay on
[#541](https://github.com/guirossibrum/VariaxWorkbench/issues/541).
Container product and version words stay in the static trace. Linux,
an authentic V30 preset, and store atomicity remain open.
