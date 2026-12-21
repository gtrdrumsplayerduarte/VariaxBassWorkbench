# Spider V30 parity audit

Parity of Spider V Remote 2.01 user actions against this app, for
[#623](https://github.com/guirossibrum/VariaxWorkbench/issues/623). The
layout is the [tab design](../design/spider-v30-design.md). Prompts are
UTF-16 strings in Windows `Spider V Remote.exe`
`5e708108639106bf422c77931a2b98a7b3687c64ae512ac27e92533ca57fc0d5`,
from pinned input 6.

**Match** means the app already does the action. **Approved deviation**
cites a recorded PODxt or Variax decision and needs no further Spider
choice. **Open** means the action is not in the app, or the Remote
contract is still missing. A recommendation is not an approved deviation
until the owner says so. USB and drivers may differ under #389. That
allowance is not a row.

The 24 rows contain **0 Match**, **0 Approved deviation**, and **24 Open**.
No Spider V30 tab exists, so none of these actions are in the app.

| ID | What Remote does | Verdict |
| --- | --- | --- |
| S01 | Shows "No Connection!" until a device is attached. | Open. #542 must name the V30 attach and the failed-identity text. |
| S02 | Selects product `0x220000` and keeps V60 and the other Spider ids out of this tab. | Open. #542. The PID table is static in the [inventory](spider-v30-inventory.md). |
| S03 | Opens a `.svl6p` from disk, including offline, with no device traffic. | Open. #544 must settle the wrapper. Unknown keys stay preserved, as the tab plan already says. |
| S04 | Saves the open preset back to disk and asks before replacing another file. | Open. #544 for the bytes. Recommendation: once the bytes exist, use the #241 atomic replace only for the file the user opened. |
| S05 | Imports a preset file onto a device slot and warns that unsaved edits are discarded. | Open. #544 for the file and #542 for the slot write. |
| S06 | Exports the selected device preset, and has a separate binary export. | Open. #544. The two exports use different targets in the [static trace](spider-v30-static-trace.md). |
| S07 | Lists device preset names and colors, and can hide that list. | Open. #542 for the list and its maximum. Hiding the column is local and does not need a device issue. |
| S08 | Choosing a slot selects it and then reads the current buffer. | Open. #542. The Windows path does select before read. Do not paint the slot first. |
| S09 | Loading another tone asks before discarding unsaved edits, with a "stop warning" checkbox. | Open. #544 for a file load and #542 for a device load. Recommendation: default the warning on, and remember the checkbox locally. |
| S10 | Stores the current tone to a device slot and waits for completion. | Open. #542 and #545. Wire success is not persistence. No automatic resend. |
| S11 | "Save as new preset" writes a new disk file or a new My Tones item. | Open. Disk side is #544. My Tones stays out; see S22. |
| S12 | Copies the active preset and warns that unsaved edits are not included. | Open. #542. The copy is of the stored tone, not the dirty buffer. |
| S13 | Paste reloads the active preset, dropping edits, and can overwrite the target slots. | Open. #542 and #545. |
| S14 | Reorder asks before reloading the active preset, then moves device slots. | Open. #542 and #545. |
| S15 | Rename of a librarian item. The failure string is "Rename failed. Please try again." | Open. #542. The window that asks for the new name was not recovered. |
| S16 | Backup writes a `.svl6a` and leaves unsaved edits out of the file. | Open. #544. Recommendation: do not offer this until an authentic archive is compared offline. |
| S17 | Restore replaces device contents from a backup. Failure title "Device restore Failure". | Open. #544 and #545. Recommendation: keep restore behind its own later approval. This design does not add it to the tab. |
| S18 | "Syncing Device Presets..." and a separate impulse-response sync. | Open. #542 for preset sync. Recommendation: omit impulse-response sync until #543 shows a V30 command. |
| S19 | The signal-flow row selects Amp, Cab, FX1–FX3, Reverb, Gate, EQ, Volume or Wah, with enable and post. | Open. #543. Compressor, IR, mic and Crossover stay off the row. |
| S20 | Moving a slider sends a parameter. Individual messages are not in this executable's strings. | Open. #543 for the value and #541 for the handler. Recommendation: edit locally and send nothing until both exist. |
| S21 | Tempo, tap and note division sit on the tone bar. | Open. #543. A global field in the seed is not device-wide persistence. |
| S22 | Login, My Tones, CustomTone publish and cloud search. | Open. Recommendation: omit them. The app must not need Line 6 services, and #404 already omits online services for the shipped editors. Not an approved deviation for Spider until the owner agrees. |
| S23 | Tuner mode blocks the whole window. | Open. #542 for the flag. Recommendation: show the Remote sentence and send nothing while it is set. |
| S24 | About, legal notices and Options. | Open. Recommendation: use #403 for Help and do not ship the vendor legal HTML. Leave Options off until its fields are named. #404 covers online help, not this Options dialog. |

File chooser titles and the progress titles are the prompts for S03–S07,
S10, S16 and S18. They are listed on the design page and are not extra
actions.
