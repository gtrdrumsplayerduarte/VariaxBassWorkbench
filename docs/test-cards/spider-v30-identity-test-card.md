# Spider V30 identity card (draft)

**The owner approved this identity-only run on 2026-12-21.** [Approval and run scope](https://github.com/guirossibrum/VariaxWorkbench/issues/542#issuecomment-7929602274)
This card covers one read-only identity exchange for
[#542](https://github.com/guirossibrum/VariaxWorkbench/issues/542).
The inquiry and reply checks come from the pinned Spider V Remote
2.01 binaries. See [Spider V wire transactions](../reference/spider-v-wire-transactions.md).
The identity exchange on the owner's amp remains unmeasured.

## Attachment and tool prerequisites

Use one host and select exactly one physical Spider V30 attachment.
Confirm USB ID `0e41:5068` and bind both MIDI directions to that
same attachment. The [measured V30 configuration](../research/spider-v30-inventory.md#usb-configuration-measured-on-the-v30)
has interface 1, USB bulk OUT `0x02`, bulk IN `0x82`, and one
MIDI cable in each direction. The static Remote route is WinMM on
Windows and CoreMIDI on macOS. For a logical MIDI port, verify
its attachment mapping before sending. Stop if the attachment or
port pair cannot be bound uniquely, is busy, or disconnects.

On Linux, the dedicated check is:

```sh
variax-workbench rig-check spider-v30-identity
```

After separate owner approval, choose **Run** on the Spider V30 card.
A pass prints `Spider V30 normal mode (USB 0e41:5068, product 0x220000).`
and `MIDI input and output released.` Any refusal, timeout, updater
mode or release failure exits without a pass. If the build says
`Spider V30 identity is unavailable in this build.`, stop there.
The build's availability is recorded on the [switch page](../switch-state.md).

The Linux route expects one ALSA MIDI port under the selected USB
attachment and a kernel that supports monotonic raw MIDI timestamps.
The mapping and exchange on the owner's host still need measurement.
Record the host OS and Workbench build. Keep session output private
until reviewed for identifying details.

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
  bytes 8–9 = `06 02`. The receive windows allow up to 1.4 s of
  polling delays plus bounded read overhead. Use buffered reads
  and stop at the attempt limits.
- Byte 4 equals the low seven bits of the stored family field. For
  products `0x220000` through `0x220005` that value is `0x22`. Byte
  4 does not by itself identify a V30.
- Mode text begins at reply byte 22. Normal mode is state 1. Updater
  mode is state 3 and stops the draft. Any other text stores neither
  state, and the run stays incomplete. A buffer that ends before
  byte 22 leaves mode unvalidated. The two literals stay in the
  pinned images at the locations on the wire page.
- On every exit, stop pending receive work and close both MIDI
  directions. Verify release through the tool's close results and
  record it. A failed release prevents a pass. Record the inquiry
  and reply times, matched fields, mode and outcome. Keep original
  replies private and omit the serial number from the report.

Record the frame boundaries separately from the original host
predicate, which leaves the first and last bytes unchecked. Report
firmware only if its string bounds, type and mode can be verified.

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
