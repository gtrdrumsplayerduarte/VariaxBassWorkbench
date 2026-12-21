# Spider V30 identity card (pending)

Draft for [#542](https://github.com/guirossibrum/VariaxWorkbench/issues/542).
The predicate and the open route are in
[Spider V wire transactions](../reference/spider-v-wire-transactions.md).

This card is not an owner procedure. The reply compares below are
static in Spider V Remote 2.01. The Windows port class is
`L6SystemMidiMsgPort` on the WinMM path in the wire transport
section. The USB interface and endpoint are still open, so the card
stays a draft and authorizes nothing. Workbench has no Spider V
identity command in this change. An agent does not open the amp.
This commit does not accept a run.

## What still blocks a run

The Windows identity port class and its WinMM send and read are in
the wire transport section. Those slots are not the Parker
multiplexor. The driver INF registers audio and MIDI for PID
`0e41:5068` and names no endpoint address. The open takes a WinMM
device index. Neither the open nor the send carries an interface
number or an endpoint address.
CoreMIDI and libusb remain separate macOS candidates. Linux has no
traced route.

Evidence required before this draft becomes a procedure:

- The interface number and endpoint address for that WinMM index.
- One capture that shows which endpoint carried the six-byte inquiry.

Until that evidence is in the wire page, the endpoint is absent and
the draft stops before any send.

## Draft predicate

A future V30 run would require all of the following, on one host and
one attachment.

- USB identity `0e41:5068` and logical product `0x220000` together.
  Subtype byte 5 is 0. V60 is PID `0e41:5069`, product `0x220001`,
  subtype 1, and fails this draft.
- One inquiry, `f0 7e 7f 06 01 f7`, and no other message. A timeout
  does not send it again. The class `0x7c` query, a librarian
  command, a program change, and audio stay unsent.
- Window 1: two reads, 200 ms of sleep before each read, requested
  length 20. Accept length exactly 17, byte 1 = `7e`, and bytes 3–7
  = `06 02 00 01 0c`.
- Window 2: ten reads, 100 ms of sleep before each read, requested
  length 128. Accept length at least 12, bytes 1–3 = `00 01 0c`, and
  bytes 8–9 = `06 02`.
- Byte 4 equals the low seven bits of the stored family field. For
  products `0x220000` through `0x220005` that value is `0x22`. Byte
  4 does not by itself identify a V30.
- Reply byte 22 is the mode text. Normal mode is state 1. Updater
  mode is state 3 and stops the draft. Any other text stores neither
  state, and the run stays incomplete. A buffer that ends before
  byte 22 leaves mode unvalidated. The two literals stay in the
  pinned images at the locations on the wire page.
- The port is closed and the release is recorded, including the send
  time, both receive times, and the endpoint provenance once the
  route section supplies it. The serial number stays omitted.

The host loops leave the first byte and the last byte unchecked. A
future run records those bytes and still applies the compares above.
The firmware string is recorded only when its length, type, and mode
are validated. The version bounds remain open, so an undelimited tail
is recorded from byte 22 through the byte before the end marker and
marked unvalidated.

Exhausted windows are the host result `0xffffdb46`. Updater mode,
subtype other than 0, a family byte other than the stored field, a
disconnect, or a tool that would change a slot, a configuration, a
driver binding, or a preset stops the draft. The panel mode is part
of the record. Recovery does not send a follow-up message.

## Practice

These frames are synthetic. They contain no amp capture. A later
practice command can apply the predicates offline. This change does
not add that command.

| Case | Frames, in order | Result |
| --- | --- | --- |
| V30 header pair | 17-byte `f0 7e 00 06 02 00 01 0c 00 00 00 00 00 00 00 00 f7`, then 12-byte `f0 00 01 0c 22 00 00 00 06 02 00 f7` | Window 1 matches. Window 2 matches with subtype 0 and family byte `0x22`. Mode is absent, so a hardware run would still be incomplete. |
| Late reply | The pair above, then another copy of the 12-byte frame after the routine has finished | The late frame is ignored. |
| Detail first | The 12-byte frame while window 1 is open | Window 1 does not match. It consumes a read. |
| V60 subtype | Window 1 matches, window 2 byte 5 is 1 | Reject. This draft accepts subtype 0 only. |
| Other family byte | Window 2 byte 4 is `0x23` while the stored product is `0x220000` | Stays unmatched until the ten reads run out. |
| Updater mode | Window 2 is long enough and byte 22 is the updater-mode literal | State 3. The draft stops. |
| Closed window | Any further frame after timeout or after accept | Ignored. The inquiry is not sent again. |

The unchecked bytes in the 17-byte example are zeros. A real
window-1 reply can differ in those positions and still match.
