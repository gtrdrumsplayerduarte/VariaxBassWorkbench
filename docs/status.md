# Status

This page lists what is verified now. An item passed offline checks unless it
says it passed on the owner's rig. An offline pass is not a hardware pass.
The full checklist, with test counts and build numbers, is in
[status history](status-history.md). Which compile-time paths are open is in
the generated [switch state](switch-state.md); other pages do not restate it.
Pending work is in the [roadmap](roadmap.md).
See [platform parity](reference/platform-parity.md) for coverage by operating system.

Rig Check was retired by the owner on 2026-12-23 ([#691](https://github.com/guirossibrum/VariaxWorkbench/issues/691)). See the [archive](archive/rig-check/) for the retired tool. Existing Workbench backups remain at `Documents/Rig Check/backup/`.

## Verified on the owner's rig

Linux, Variax 600 firmware 3.10 through PODxt Live firmware 3.01:

- Device check steps 1–3, identity, current settings, and library backups.
  The Variax backup changes presets while it reads, then tries to switch back.
  The PODxt backup does not change the current tone.
- Variax edit-buffer audition of Reso-5 and a −6 dB trim, read back, with
  stored presets unchanged (#176, 2026-11-24).
- Variax stored-preset writes in the #238 ladder, rungs 4a–4c, including
  a rename, a restore, and a return to the starting preset (2026-11-25).
- PODxt Live edit-buffer edits and undo in the owner-run probe (2026-11-22
  and 2026-11-23), including the model groups, NOTE, tempo, and mic runs.
- Linux detection, Refresh guitar, and the rig lock (build 21,
  2026-11-24). Later notice and startup paths still need their own runs.
- One macOS owner session, Build 778 on 2026-11-30, completed PODxt library
  sync (299 of 299), then Variax library sync (60 of 60), and later
  attachment presence checks. One Follow identity was silent and then
  recovered. This is one session, not full macOS acceptance.

## Verified offline, hardware still pending

- The Spider V30 diagnostic captures the Parker librarian hello, handshake and current-buffer read in order. Fake MIDI fixtures cover the exact requests, recording both handshake words and the read status and body, and stopping on a missing reply. The owner observed status −6 with the earlier hello-only sequence. The revised sequence awaits owner hardware capture. See the [switch state](switch-state.md) for availability. [#716](https://github.com/guirossibrum/VariaxWorkbench/issues/716), [#718](https://github.com/guirossibrum/VariaxWorkbench/issues/718)
- The Linux Spider V30 owner diagnostic records passive MIDI followed by a single identity inquiry in one new report. Fake transports cover order, skip, stop, reply capture and release. The [switch page](switch-state.md) records availability. An owner run completed the passive and identity steps ([#700](https://github.com/guirossibrum/VariaxWorkbench/issues/700)).

- Linux PODxt Live detection waits for ALSA permissions using the same bounded retry as attachment opens. Offline fixtures cover delayed access after power-on, cancellation during the wait and the visible Retry after a permanent denial. The owner's plug-in and power-on check is pending. [#698](https://github.com/guirossibrum/VariaxWorkbench/issues/698)

- The shared Variax writer gives an identified 500/700 a 500 ms quiet interval after a full program upload. Fake clocks cover startup, held edits, preset stores and bank-task playback, including cleanup after cancellation or ambiguous final-chunk delivery. The 300/600 timing is unchanged. The interval remains untested on hardware. [#696](https://github.com/guirossibrum/VariaxWorkbench/issues/696)

- Variax 500/700 editor and CLI bank-name actions use the shared 18-character read and write procedure at the exact 3.10 identity. Fake transports cover the program-change pause, name request and reply, and the post-store pause on the five admitted route classes. On a Variax 500 (firmware 3.10, Windows 11, standalone USB Interface with WinUSB) a contributor stored one bank name and read it back in a full backup. Other routes and the 700 remain untested. [#680](https://github.com/guirossibrum/VariaxWorkbench/issues/680) · [Switch state](switch-state.md)

- Variax 500/700 Sync admits the exact 3.10 identity to the shared editor and CLI procedure. Fake routes verify that it writes each dirty bank name before that bank's selected presets, runs the CLI command with a bank name and its preset, and stops on a preset store timeout. A supplied baseline from another Variax model is refused before any store. Sync of one modified model passed on the same contributor's Variax 500; Sync of a bank name together with a model is untested on hardware. [#679](https://github.com/guirossibrum/VariaxWorkbench/issues/679) · [Switch state](switch-state.md)

- Variax 500/700 Write to device uses the shared single-preset store at the exact 3.10 identity. Connection refresh binds the editor library and recalls the working program once under the owner-approved startup deviation. A contributor stored and restored one position on a Variax 500 (firmware 3.10, Windows 11, standalone USB Interface with WinUSB) with verified full backups; the other 59 programs and 12 bank names stayed identical ([report](https://github.com/guirossibrum/VariaxWorkbench/issues/722)). Fake transports store all 60 positions once each at their own flash index, stop a multi-slot write at the first silent store, and run Read unmodified and Revert, which keep the 500/700 model product. Write to device is also in **Model actions**. A 500 connected for editing shows no "offline only" label. A second run on 2026-12-28 repeated the store on two positions and passed Cancel, which stored nothing, and Read unmodified of one position, the action Revert also uses; 57 of 60 programs stayed byte-identical and the three written ones differ only by rounding, apart from one new name. The remaining positions, multi-slot writes, other routes and the 700 are untested on hardware. [#678](https://github.com/guirossibrum/VariaxWorkbench/issues/678) · [Switch state](switch-state.md)

- The Variax 500/700 String Volume Setup uses the shared six-slider editor and CLI procedure at the exact 3.10 identity. Fake standalone USB Interface and PODxt Live relay routes exercise the starting read, slider preview, Cancel restoration and OK store. Physical editing and flash persistence remain untested. [#681](https://github.com/guirossibrum/VariaxWorkbench/issues/681) · [Switch state](switch-state.md)

- Windows PODxt VDI String Volume Setup uses the shared Variax dialog and checked interface claims. Fake Windows, Linux and macOS VDI links match the same read, preview, cancel, store and cleanup scripts. The [route switches](switch-state.md) gate access. Windows hardware remains untested ([#672](https://github.com/guirossibrum/VariaxWorkbench/issues/672)).

- Windows PODxt VDI and standalone USB Interface status use the shared Variax identity names for Bass members 2 and 6. Eight fake Linux and Windows cases verify the names, checked release, and the absence of read or write operations. Windows hardware verification remains pending ([#673](https://github.com/guirossibrum/VariaxWorkbench/issues/673)).

- The offline Variax library browser test opens an aliased home and uses the canonical paths returned by the browser. It checks navigation, non-overwriting rename and refusal to trash a file from another directory ([#675](https://github.com/guirossibrum/VariaxWorkbench/issues/675)).

- Five offline Variax stream replay tests require the pinned-glibc or host-standard editor math profile. The portable-only profile skips those five because it refuses rendered edits and still runs the other stream tests ([#674](https://github.com/guirossibrum/VariaxWorkbench/issues/674)).
- The Variax 500/700 CLI live-edit send rechecks the admitted family on the editor connection. Offline coverage also exercises Write selected, Sync and String Volume admission. The CLI edit and store paths are untested on 500/700 hardware. [#683](https://github.com/guirossibrum/VariaxWorkbench/issues/683) · [Switch state](switch-state.md)
- Variax 500/700 firmware 3.10 uses the shared working-buffer editor procedure. Fake transports exercise a full program, tone CC 79 and difference spans on three standalone USB Interface routes and two PODxt Live relay routes. They also reject the wrong member and firmware before opening the editor session. Physical editing remains untested. See [#677](https://github.com/guirossibrum/VariaxWorkbench/issues/677), [switch state](switch-state.md) and [cross-platform CLI work](https://github.com/guirossibrum/VariaxWorkbench/issues/683).


- The session log and Variax editor use the adapter route recorded on the attachment. Offline fixtures cover Windows PODxt and relayed Variax WinUSB route labels, an unavailable route, and editor routing without a macOS registry ID. [#656](https://github.com/guirossibrum/VariaxWorkbench/issues/656)

- The shared Workbench and UI gallery shell uses the app's dark theme for light and dark system settings. An offline egui regression test checks panel and text colors for both settings. Native Windows light-mode screenshot acceptance is pending. [#651](https://github.com/guirossibrum/VariaxWorkbench/issues/651)

- Windows GNU all-target Clippy covers both the release and USB feature profiles. The USB check compiles the shared ordered PODxt and CLI fake-transport fixtures. [#653](https://github.com/guirossibrum/VariaxWorkbench/issues/653)

- Windows release builds of Variax Workbench use eframe’s Direct3D 12 renderer and Windows GUI subsystem. Startup failures show the reason and log folder in a message box and record the failure in the session log. Offline checks cover message text, GNU cross-build and PE headers/imports. Native Windows VM acceptance is pending. [#649](https://github.com/guirossibrum/VariaxWorkbench/issues/649)

- The Windows ZIP ships the pinned, unchanged Zadig 2.9 with its GPLv3 license. The connection window and `diagnostics windows-driver-setup` list the connections that still need WinUSB, give the Zadig steps and the way back to the Line 6 driver, open the bundled Zadig after checking its SHA-256, and recheck the binding. The guided setup is untested on Windows hardware. [#646](https://github.com/guirossibrum/VariaxWorkbench/issues/646) · [Switch state](switch-state.md)

- The passive Windows driver diagnostic reports the driver service for the PODxt Live parent and its present USB interfaces and the Variax USB Interface. The connection window, session log and `diagnostics windows-driver-status` report the same binding categories. Driver status is untested on Windows hardware. [#645](https://github.com/guirossibrum/VariaxWorkbench/issues/645) · [Switch state](switch-state.md)

- A contributor tested reads on a Variax 500 through the Windows standalone Variax USB Interface. A later connect test confirmed its identity read on Windows 11 hardware (firmware 3.10, WinUSB): family 7, member 0, 17-byte reply about 38 ms after the request, followed by at least one second of quiet ([#693](https://github.com/guirossibrum/VariaxWorkbench/issues/693), test for [#692](https://github.com/guirossibrum/VariaxWorkbench/issues/692)). The route needs the WinUSB driver. Offline tests cover rejection of a stale Windows attachment after removal and return at the same USB coordinates. The Variax 500 profile offers identity, current preset read and library backup for family 7, member 0, firmware 3.10. Write to device, Sync and bank-name results on Variax 500 hardware are listed above; Write to device and Sync for the Variax 300/600 are untested on Windows hardware. [#262](https://github.com/guirossibrum/VariaxWorkbench/issues/262) · [#639](https://github.com/guirossibrum/VariaxWorkbench/pull/639) · [Switch state](switch-state.md)
- The Variax contributor connection test records universal identity, host receive timing and the quiet interval in plain text and JSONL. Scripted relay and standalone transports verify identity-only sends, silence and checked release. Windows standalone Variax USB Interface identity and quiet-interval checks are confirmed on Variax 500 hardware as above; other route classes remain untested on hardware ([#692](https://github.com/guirossibrum/VariaxWorkbench/issues/692), [#693](https://github.com/guirossibrum/VariaxWorkbench/issues/693)).
- Editor Save As, New Variax file and Variax Save model as support confirmed atomic replacement of eligible models and presets. Libraries require a new destination. Offline fixtures cover cancellation, custom-named backup refusal, failed writes and the CLI `--replace` flag. Native macOS and Windows dialog checks are pending ([#633](https://github.com/guirossibrum/VariaxWorkbench/issues/633)).
- Startup waits for all connection cards to finish before opening an editor. Fake Linux and macOS route profiles verify that the Variax card publishes progress and completion after the PODxt finishes. Timed identity checks defer during a companion library sweep. The owner's macOS retest is pending ([#635](https://github.com/guirossibrum/VariaxWorkbench/issues/635)).

- Variax Bass 700/705 active-buffer, single-slot and 48-slot read paths were
  confirmed by a contributor on Bass 705 hardware (firmware 2.01, Windows 11,
  standalone Variax USB Interface with WinUSB) through the CLI. The 48 blocks
  covered slots 40–6F with valid checksums; factory slots 58–6F matched the
  2.01 .vxf model blocks word for word. The same three read paths are available
  in the app window and CLI. A recognized Bass shows "Read-only device access"
  and its read buttons on the startup Device connections screen, in the
  connection window and on Home. The contributor confirmed these reads in the
  app window on the same Bass 705 setup, from the startup screen and from Home:
  both 48-slot captures matched each other and the earlier captures byte for
  byte, and a cancelled read recovered after a power cycle. The repeated read
  after an invalid reply, the connection window and the Bass 700 remain
  untested on hardware. Offline GUI tests check the controls in each place, picker cancellation, read
  progress, worker cancellation and preservation of an existing output file.
  The contributor procedure is the [GUI read-only test card](test-cards/variax-bass-gui-read-test-card.md).
  Fake protocol transcripts cover both members, wrong identity, short reply,
  checksum failure, timeout and cancellation. The [switch inventory](switch-state.md)
  lists path availability ([#620](https://github.com/guirossibrum/VariaxWorkbench/issues/620),
  [#621](https://github.com/guirossibrum/VariaxWorkbench/pull/621),
  [#694](https://github.com/guirossibrum/VariaxWorkbench/issues/694)).
- Variax Bass 705 (firmware 2.01) slot stores and RAM-only live edits are implemented in the app and CLI behind closed [switches](switch-state.md). No original bass editor exists, so this departs from the originals. A store accepts slots 40–57, refuses word 1 bit `0x100000`, requires the `71` reply and reads the slot back; the live edits send only commands `28`, `15` and `40`. Fake transports cover the request bytes, checksum, accepted, rejected and missing replies, a slot that reads back differently, refused blocks and slots, other identities and cancellation. These paths are untested on hardware ([test card](test-cards/variax-bass-write-test-card.md)). [#723](https://github.com/guirossibrum/VariaxWorkbench/issues/723) · [Protocol](research/variax-bass.md#workbench-writes)
- Variax identity names members 2 and 6 "Variax Bass" and "Variax Bass 705" in the CLI device workflow and live read summary. Synthetic identity tests cover members 0–6. A contributor observed member 6 on Bass 705 hardware with firmware 2.01 ([#620](https://github.com/guirossibrum/VariaxWorkbench/issues/620), [#621](https://github.com/guirossibrum/VariaxWorkbench/pull/621), [#694](https://github.com/guirossibrum/VariaxWorkbench/issues/694)).
- PODxt in-tree grouped drag swap, insertion and copy preserve selection order; identical valid swaps and file drops mark slots unsynchronized. Offline fake-snapshot GUI and CLI coverage performs no device sends ([#573](https://github.com/guirossibrum/VariaxWorkbench/issues/573)).
- PODxt OS file drops open a single tone or library by type without choosing a device row; fixed device-bank self-drops are no-ops and different patch types are rejected. Synthetic GUI and CLI tests cover the offline paths ([#573](https://github.com/guirossibrum/VariaxWorkbench/issues/573), [#612](https://github.com/guirossibrum/VariaxWorkbench/issues/612)).

- PODxt device-tree clipboard copy and paste use the first selected slot, including multi-selection, and mark an identical pasted slot unsynchronized; fake snapshots and CLI tests verify no device send ([#573](https://github.com/guirossibrum/VariaxWorkbench/issues/573)).

- The PODxt file browser and CLI can create folders, rename without replacement, and request confirmed system Trash for selected items; fake Trash checks cover ordered multi-selection and per-folder decisions without deleting user files ([#573](https://github.com/guirossibrum/VariaxWorkbench/issues/573)).
- Offline software capture supports packed and 32-bit-container S24 at exactly 78125/2 Hz, with exact tuple matching; inactive ALSA buffer admission requires packet-size evidence. Synthetic lifecycle and boundary tests apply; no native audio route is opened ([#610](https://github.com/guirossibrum/VariaxWorkbench/issues/610)).

- The PODxt file browser and CLI can create folders, rename a selected local item without replacement, and request confirmed system Trash for a selected item; fake Trash checks cover the adapter without deleting user files ([#573](https://github.com/guirossibrum/VariaxWorkbench/issues/573)).
- Offline PODxt editor and CLI controls show source-initialized values for missing models and parameters, without modifying the source file. Synthetic file, GUI and CLI coverage applies; other original read-time mutations and model companions remain pending ([#572](https://github.com/guirossibrum/VariaxWorkbench/issues/572)).
- Opening a single offline PODxt Live tone initializes the 83 registered controls in memory without marking it dirty; later save serializes them. Synthetic Java, GUI, file and CLI tests cover this slice; other post-router layouts and bundles remain pending ([#572](https://github.com/guirossibrum/VariaxWorkbench/issues/572)).
- The PODxt file browser and CLI list tone files by name or extension, with offline synthetic ordering checks ([#573](https://github.com/guirossibrum/VariaxWorkbench/issues/573)).
- PODxt file compatibility ([#574](https://github.com/guirossibrum/VariaxWorkbench/issues/574)): the [matrix](reference/pod-presets.md#file-compatibility-matrix-574) includes 23 librarian save-and-reopen cells, three locked-edit refusals and nine mixed-target refusals. The Java reader matches 23 librarian projections and reopens all four edited and copied editor fixtures; the odd-chunk reader difference is verified offline and Bass translation is complete ([#605](https://github.com/guirossibrum/VariaxWorkbench/issues/605), [#606](https://github.com/guirossibrum/VariaxWorkbench/issues/606), [#608](https://github.com/guirossibrum/VariaxWorkbench/issues/608)). An original X3 fixture remains unavailable.
- The twelve-string tuning controls fit the compact original-style band. Workbench 1.75 `modules.variax.editor.L6VariaxEditor` uses eight-point, format-stripped value labels and icon reset and lock controls; the app retains full reset wording in its tooltip and accessible name. Offline rendered and interaction checks cover compact and wide sizes; native visual acceptance remains pending ([#592](https://github.com/guirossibrum/VariaxWorkbench/issues/592)).
- The Variax tuning band fits the editor at small and large sizes. A drawn semitone diagram keeps all six tuning dots on their string rows in six- and twelve-string models. Offline paint and interaction checks cover both models at 1× and 2×. Owner visual acceptance is pending ([#632](https://github.com/guirossibrum/VariaxWorkbench/issues/632)).
- The Variax tuning toggle reads Enable or Disable. The tuning band ends at the footer margin and uses the same drawn ♭ and ♯ at each size. Offline layout checks cover both labels and the footer spacing at 1× and 2×. Owner visual retest is pending ([#638](https://github.com/guirossibrum/VariaxWorkbench/issues/638)).

- Home uses shared responsive cards for verified connected devices and other supported devices; connected cards offer live and offline editors, and guitar recovery appears on its supported card. Fake layout and action tests cover connection and disconnection states. Physical verification remains pending ([#587](https://github.com/guirossibrum/VariaxWorkbench/issues/587)).
- PODxt Live suppresses a repeat click on the verified playing channel when the selected draft is already playing; fake transport checks cover unverified and queued selections ([#583](https://github.com/guirossibrum/VariaxWorkbench/issues/583)). Owner hardware acceptance is pending.
- Linux Variax Follow resends identity once on the same open PODxt VDI route after a silent request, then allows scheduled identity recovery to take the route from passive input. Fake tests cover the resend, repeated silence and recovery. Startup Follow on the owner rig remains pending ([#699](https://github.com/guirossibrum/VariaxWorkbench/issues/699)).
- Linux PODxt raw-MIDI opens retry a temporary permission denial for up to two seconds; fake tests cover recovery, timeout and cancellation. Replug verification on hardware remains pending ([#581](https://github.com/guirossibrum/VariaxWorkbench/issues/581)).
- Paired Variax String Volume uses the PODxt receiver companion lease; fake tests cover foreground save handling, cancellation and presence quiet time. Live edits use the held Follow session on the same lease, with checked release when Follow ends. An integrated fake covers a save notice during an edit and its delayed PODxt read. Sync retains its scoped direct rig lock, as in the original transfer flow. Physical verification remains pending ([#593](https://github.com/guirossibrum/VariaxWorkbench/issues/593); missed-save hardware check [#447](https://github.com/guirossibrum/VariaxWorkbench/issues/447)).
- String Volume Setup in the editor and CLI uses the standalone Variax USB Interface on macOS and Windows. Fake macOS and Windows standalone links match the Linux standalone read, slider initialization, preview, cancel, store and cleanup scripts. The new routes are untested on hardware. [#668](https://github.com/guirossibrum/VariaxWorkbench/issues/668)
- Windows desktop Variax 300/600 Sync uses the shared scoped procedure on the standalone USB Interface through WinUSB. Fake Linux and Windows standalone links match the store and checked-release transcript. Windows hardware verification is pending. [#686](https://github.com/guirossibrum/VariaxWorkbench/issues/686)
- The Windows Variax 300/600 CLI offers Write to device, Sync, Read unmodified and Revert through the standalone Variax USB Interface with WinUSB. A fake standalone transport verifies the command transcripts and checked release. The route remains untested on hardware for these commands. [#670](https://github.com/guirossibrum/VariaxWorkbench/issues/670)
- The macOS Variax Device CLI offers Write to device, Sync, Read unmodified and Revert on the standalone USB Interface and PODxt VDI routes. Fake transcripts cover selected stores, acknowledgment timing, reload to a new file and checked release. Both routes remain untested for these commands on hardware. [#669](https://github.com/guirossibrum/VariaxWorkbench/issues/669)
- String Volume Setup uses the shared Variax dialog on the macOS PODxt VDI route. Fake Linux and macOS VDI links match the same read, slider initialization, preview, cancel, store and cleanup message scripts. Hardware verification is pending ([#671](https://github.com/guirossibrum/VariaxWorkbench/issues/671)).

- Shared Close and Quit prompts identify the current tab and other unsaved
  tabs; offline titles carry an offline marker and disabled shared Save buttons
  explain their reason. Offline UI tests cover mixed Live/Offline steps and
  retain the existing draft and device-traffic checks ([#342](https://github.com/guirossibrum/VariaxWorkbench/issues/342)).

- A below-3.00 PODxt Live identity remains in checking while awaiting the next USB enumeration, with a bounded still-starting retry state; other unsupported identities remain unverified. Cold-start hardware retesting is pending ([#590](https://github.com/guirossibrum/VariaxWorkbench/issues/590)).
- A completed, verified device sync or confirmed session-library reuse opens its editor after the connection completion delay. The shared shell rechecks the attachment, keeps an active editor focused and records the action; fake startup, disconnect and replug tests cover the transition. Hardware verification remains pending ([#587](https://github.com/guirossibrum/VariaxWorkbench/issues/587)).
- Same-host Variax reconnect identifies the current slot without a sweep and reconciles the four owner cases. Fake transports cover the read sequence, sends and preserved drafts. The same-session identity rule is recorded under #636. Hardware verification remains pending ([#582](https://github.com/guirossibrum/VariaxWorkbench/issues/582)).
- PODxt CLI edit-buffer transfers, Apply, Recover and the disabled whole-tone diagnostic use the retained receiver with the GUI's message order. Fake wire transcripts cover Apply, Recover, patch Get/Send and diagnostic resend; hardware verification is pending ([#596](https://github.com/guirossibrum/VariaxWorkbench/issues/596)).
- Linux and macOS PODxt CLI Live sessions retain the verified route for direct edits, apply observed Follow notices, and accept or cancel a pending Undo during an in-flight send. Fake links and channel-driven input cover the retained read, stale binding, Follow reads and saves, Undo and cancellation; physical verification is pending ([#588](https://github.com/guirossibrum/VariaxWorkbench/issues/588), [#595](https://github.com/guirossibrum/VariaxWorkbench/issues/595)).
- Variax tone follow retains observed tone with Save off and applies it while Save is on; enabling Save locally copies the last observation when available. Fake coverage verifies the model behavior; owner hardware verification remains pending ([#202](https://github.com/guirossibrum/VariaxWorkbench/issues/202)).
- Entering the editor offline during startup leaves device downloads running. The shared shell shows both families' waiting, reading, cancellation, and empty or failed-library states; explicitly opened offline files remain editable. Fake readers cover both family sequences, queued and running cancellation, and the PODxt decision between checked sessions. The startup connection window itself has no Cancel control. Owner hardware verification remains pending ([#568](https://github.com/guirossibrum/VariaxWorkbench/issues/568)).
- The Variax startup read identifies a unique bank and slot from the captured working buffer and current bank name before showing the library. Missing, duplicated or ambiguous results retain the working buffer without guessing a slot. Fake transport coverage is offline; hardware verification is pending ([#571](https://github.com/guirossibrum/VariaxWorkbench/issues/571)).
- PODxt first refresh reads the program and edited state in separate checked sessions, with the save decision between them. The GUI and CLI support save, discard and cancel; Cancel sends the open tone before the edited-state read. Scripted tests cover both GUI edit timings and the CLI link order. Physical verification is pending ([#568](https://github.com/guirossibrum/VariaxWorkbench/issues/568)).

- First-launch backup decision records preserve a Workbench HD Skip alongside
  Variax and PODxt choices. HD backup verification and the dialog integration
  remain pending ([#536](https://github.com/guirossibrum/VariaxWorkbench/issues/536)).

- After a verified same-route PODxt return, the editor reads the playing tone
  once and retains earlier edits as session drafts; fake transport tests cover
  read success, failure, staged edits and waiting for identity checks through
  repeated re-enumeration. This is not hardware verification
  ([#575](https://github.com/guirossibrum/VariaxWorkbench/issues/575)).
- Windows PODxt Live WinUSB discovery, identity and editor current-tone read use the shared PODxt procedures with a checked attachment epoch and interface release. The editor read has a CLI equivalent through `device download podxt --startup-tone`. The route requires the [switch](switch-state.md) and remains untested on Windows hardware ([#642](https://github.com/guirossibrum/VariaxWorkbench/issues/642)).
- Windows PODxt Live editor control edits, sends, undo and stores use the shared edit and store procedures through scoped WinUSB sessions. The same route serves the existing standalone CLI edit and store commands. Linux scripted transports cover message order and store acknowledgement, rejection and timeout on the Windows route class. The [route switch](switch-state.md) remains closed and Windows hardware behaviour is untested ([#642](https://github.com/guirossibrum/VariaxWorkbench/issues/642)).
- Windows Variax through PODxt Live VDI uses the shared identity and current-settings procedures on WinUSB interface 1. Editor Get and the existing CLI reads use scoped claims. Scripted tests cover the single identity resend, 32-word relay limit and revocation of stale selections after re-enumeration. The [route switches](switch-state.md) gate access. Windows hardware is untested ([#658](https://github.com/guirossibrum/VariaxWorkbench/issues/658)).
- Windows Variax VDI library backup uses the shared sweep from Device Check, the first-launch offer and the CLI. Fake WinUSB transcripts cover 60 settings and 12 bank names, checked release, the Variax 500 read-only profile, and verification of the recorded backup folder. The [route switches](switch-state.md) gate access. Windows hardware is untested ([#659](https://github.com/guirossibrum/VariaxWorkbench/issues/659)).
- Windows Variax VDI live editing, Write to device and Sync share the editor session and scoped library procedures used on Linux. Fake Windows and Linux transcripts cover live sends, the 100 ms preset store sequence, and bank-name timing, send failure and checked release. The [route switches](switch-state.md) gate access. Windows hardware is untested ([#660](https://github.com/guirossibrum/VariaxWorkbench/issues/660)).
- Windows Variax VDI Device Check use the shared device procedures with checked WinUSB claims. Follow uses the shared event stream and reconnect rechecks guitar identity on the new attachment. Fake routes cover Device Check identity and settings, Follow notifications and reuse of the existing tab and library after a verified return. The [route switches](switch-state.md) gate access. Windows hardware is untested ([#661](https://github.com/guirossibrum/VariaxWorkbench/issues/661)).
- Windows Variax VDI Device CLI covers identity, current settings, library download and backup, Write to device, Sync, Read unmodified and Revert using the shared family procedures. Fake transcripts cover checked release and publishing a new library copy for reads. The [route switches](switch-state.md) gate access. Windows hardware is untested ([#662](https://github.com/guirossibrum/VariaxWorkbench/issues/662)).
- Windows PODxt Live library backup uses the shared 299-entry sweep and reports progress, counts and the output folder in the app and CLI. The first-launch offer uses the existing per-family manifest and Skip checks, and the Windows worker opens the verified attachment selected for backup. Fake Windows-route transcripts cover complete and partial backups and verification of a recorded nondefault folder. The [route switch](switch-state.md) remains closed and Windows hardware behaviour is untested ([#642](https://github.com/guirossibrum/VariaxWorkbench/issues/642)).
- Windows PODxt Live Device Check uses the shared consent ladder for USB recognition, PODxt identity and current-tone read, with checked WinUSB release and the usual sanitized report. A fake Windows route covers the staged requests, session rows and refusal after failed release. The [route switch](switch-state.md) remains closed and Windows hardware behaviour is untested ([#664](https://github.com/guirossibrum/VariaxWorkbench/issues/664)).
- Windows PODxt Live Follow and tuner use the shared receive and tuner procedures through scoped WinUSB links. The editor uses the shared reconnect flow to read the current tone after a replacement attachment verifies. Fake Windows-route fixtures cover ordered Follow notices, tuner on and off, and an attachment returning at the same coordinates. The [route switch](switch-state.md) remains closed and Windows hardware behaviour is untested ([#665](https://github.com/guirossibrum/VariaxWorkbench/issues/665)).
- Windows PODxt Live Device CLI commands use the shared scoped and retained workflows with WinUSB attachment checks and checked release. Scripted Windows-route links cover reads, diagnostics, downloads, backup, Follow, Tuner, tone audition, editing and stores. The [route switch](switch-state.md) remains closed and Windows hardware behaviour is untested ([#666](https://github.com/guirossibrum/VariaxWorkbench/issues/666)).
- Windows PODxt Live Locker Sync uses the shared Line 6 Edit block in the GUI and CLI. Scripted Linux and Windows routes verify the same identity, addressed writes, single commit and post-acknowledgement selection, with checked release. The [WinUSB route switch](switch-state.md) remains closed and Windows hardware behaviour is untested ([#687](https://github.com/guirossibrum/VariaxWorkbench/issues/687)).
- PODxt USB and Variax cable returns use the same disconnected, reconnecting and connected display. The connection window closes after a verified recovery and keeps actionable identity, sync and prolonged disconnect errors visible. A verified same-model return keeps the current edit tab and library and resumes live editing. Routine reuse details stay in the log. Offline macOS and Linux replug fixtures cover the presentation. Native notification sources feed the shared reconnect flow. Offline fixtures cover a burst between passive inventory polls for macOS registry, Linux topology and Windows instance identities. Owner macOS and Linux checks remain pending ([#636](https://github.com/guirossibrum/VariaxWorkbench/issues/636), [#561](https://github.com/guirossibrum/VariaxWorkbench/issues/561)).
- PODxt save-notification TRACE records correlate observer arrival and bookkeeping completion with selection, recall echoes and baseline; offline fakes cover completed, outstanding, partial and absent notices. The trace does not establish physical store completion ([#555](https://github.com/guirossibrum/VariaxWorkbench/issues/555)).
- Diagnostics and backup folder reveal share a desktop opener that reports completion while the folder window is still open. Offline fake-launcher tests cover a launcher that stays alive, an early exit error, and a start error ([#637](https://github.com/guirossibrum/VariaxWorkbench/issues/637)).
- Session logs retain two whole session groups, protecting active writers; TRACE uses a nonblocking unbounded queue, with burst and retention fixtures in temporary folders ([#597](https://github.com/guirossibrum/VariaxWorkbench/issues/597)).
- Workbench HD's shared fake upload flow classifies synthetic `0x71` and `0x66` responses, exercises fragmented replies and five-second waits, and feeds the existing GUI and CLI actions; no native send or hardware acceptance is claimed ([#533](https://github.com/guirossibrum/VariaxWorkbench/issues/533)).
- A fake paired guitar check keeps the ordered PODxt save observer active through a notice and matching delayed read; receiver gaps and their causes are logged at TRACE. Owner retest remains pending ([#447](https://github.com/guirossibrum/VariaxWorkbench/issues/447)).

- The #506 research harness builds a bounded type-0 stream and maps a private region into a separate Y window. The emulated stream consumed its input and reached the later check entry; synthetic tests cover the builder, bounds, hashes and guard. DMA transfer behavior and hardware timing remain unverified ([details](research/jtv-handler-emulation.md)).

- Passive Line 6 USB classification preserves shared-ID aliases and logs
  redacted classifications; Linux and macOS fake inventory tests cover the
  admitted and unsupported split. Windows passive metadata parsing and the
  connection list and CLI labels have offline fixture coverage; hardware
  verification remains open in [#553](https://github.com/guirossibrum/VariaxWorkbench/issues/553).

- PODxt Mod NOTE edits synchronize an active Delay NOTE's TIME in synthetic
  offline fixtures, including selecting Off again; see the [control matrix](reference/podxt-live-control-matrix.md#mod-notespeed-offline-behavior) (#29).
- PODxt Delay NOTE edits synchronize active Mod SPEED in synthetic offline
  fixtures, including repeat selections and Off (#29).
- PODxt tuner note and deviation waits pass channel and wrapped-controller
  notices to Follow while the requested reading completes. A fake verifies
  delivery order and physical tuner-off without an off echo ([#419](https://github.com/guirossibrum/VariaxWorkbench/issues/419)).

- Linux allows one automatic guitar driver recovery on the eligible PODxt Live
  USB attachment observed at launch. Later unbound attachments require consented
  Retry. Injected tests cover launch readiness, replacement and manual recovery
  ([#420](https://github.com/guirossibrum/VariaxWorkbench/issues/420)).

- [#549](https://github.com/guirossibrum/VariaxWorkbench/issues/549) compares
  two synthetic legacy electric preset target IDs and exercises a bounded
  fake read with shared identity, factory and editable program selection,
  partial factory data, checksum ranges, read failure and injected release
  failure. Synthetic GUI and CLI seams distinguish a partial factory preview
  from a checksum-verified editable read after checked release.
  Twelve 500/700-targeted archive proxies match the initialized original host
  offline; the 300/600 factory prefixes differ and 500/700 factory inputs remain
  unavailable.
  [Scope and evidence](reference/preset-files.md#electric-variax-500700-prerequisites).

- The [#509 X3 dispatcher fixture](research/firmware-x3-dispatch.md#synthetic-tone-isolation-and-host-control-flow)
  checks synthetic tone isolation on bean and Live emulations and models host
  comparison and first- and second-failure branches corroborated statically
  in both Windows and macOS GearBox. Endpoint binding, actual replies and
  stored-slot persistence remain unverified. Its pinned Live archive is
  identified by SHA-256 `b884ec51b17adb9fa9eaa17cf54dc586daff788f7a8a6ecfa171607e0f12a2d4`;
  the display version 2.01 is inferred from its recorded version fields.
  A [static Pro reset trace](research/firmware-x3-dispatch.md#pro-reset-and-ram-initialization)
  identifies its RAM copy and branch; Thumb entry decoding and Pro receiver
  behavior remain unresolved. The guide's X3 Live Variax controls are on-device;
  their GearBox action and VDI transaction are unverified. Resume the distinct
  endpoint, receiver and persistence gaps with the source-qualified evidence
  listed in the [X3 wire reference](reference/x3-wire-transactions.md#what-remains-unverified).
  Pinned Linux source and reported historical descriptors now bound bean and
  Live bulk endpoint inventory; original-host pipe binding, Pro descriptors,
  physical replies and persistence remain unverified. Source-qualified X3 and
  Live connection data and fake Linux startup checks do not admit a native
  route, run startup on hardware or open audio. Passive classification marks
  those two IDs supported pending a route; Pro remains a known unsupported ID.

- The [#25 application receiver](research/receiver-simulation.md#workbench-application-write-transcript-replay)
  covers 17 synthetic session and edit-buffer cases and two existing terminal-run
  and unknown-baseline tests. DSP bypass adds five prefix cases and one cleanup
  sequence. Bank names add five write prefixes and a RAM readback sequence.
  Preset-store adds seven abstract call paths and a reply-evidence test.
  Physical behavior remains unverified by this model.

Each of the eight selected [#33 offline suites](https://github.com/guirossibrum/VariaxWorkbench/issues/33#issuecomment-7424641842)
met its own fivefold target.

| Suite | Distinct baseline → verified total |
| --- | ---: |
| [Original-reference Variax full programs](research/host-wide-corpus.md#fivefold-corpus-33) | 2,322 → 11,610 |
| [Legacy VWM files](guides/bank-editor.md#individual-legacy-vwm-file-coverage) | 4,432 → 44,170 |
| [VWB banks](guides/bank-editor.md#distinct-bank-and-collection-coverage) | 264 → 4,390 |
| [L6C collections](guides/bank-editor.md#distinct-bank-and-collection-coverage) | 23 → 4,250 |
| [Checked Variax library transport](reference/variax-shared-procedures.md#offline-checked-library-sweep-33) | 17 → 160 |
| [In-memory Variax main-code receiver](research/receiver-simulation.md#main-code-receiver-fault-expansion-33) | 236 → 1,793 |
| [Individual PODxt Live saved-tone CLI edits](reference/editor-file-transitions.md#saved-podxt-live-tone-edit-matrix-33) | 8 → 54 |

[#6](https://github.com/guirossibrum/VariaxWorkbench/issues/6#issuecomment-7119393487)
completed the scoped Rust/native comparison. The #33 extension matched
all 11,617 executions byte-for-byte in each original engine lifetime mode.
The [synthetic measurement fixtures](archive/rig-check/guide/audio-steps.md#offline-synthetic-measurement-fixtures-33)
check bend pitch over time, overlapping stem timing and calibrated decay
against analytical targets. Model-specific, combined signal and physical
comparisons remain pending.

Editors and CLI:

- `session open-downloaded-group` opens explicitly listed completed captures
  in order and focuses the first successful tab. A synthetic CLI fixture
  verifies partial success and typed results. Native group discovery and
  download remain pending ([#316](https://github.com/guirossibrum/VariaxWorkbench/issues/316)).
- The guitar retry control stays visible and fixed during a pending check after
  a known loss, with retry disabled until it can be queued. A fake presence
  fixture covers loss, checking and recovery. Native verification remains open
  ([#552](https://github.com/guirossibrum/VariaxWorkbench/issues/552)).
- The Variax connection card labels a retained library from an earlier
  attachment as unverified and points to Refresh. Offline fixtures cover
  same-attachment revalidation, changed-attachment reuse, checked Refresh,
  and the existing refusal to use historical data for live preset actions
  ([#240](https://github.com/guirossibrum/VariaxWorkbench/issues/240)).
- Variax pickup artwork and pointer hits use the original integer anchor and
  pixel-center sampling. Offline fixtures cover the Special Bird edge case
  and preserve drag values and Undo. Owner visual acceptance remains open
  ([#190](https://github.com/guirossibrum/VariaxWorkbench/issues/190)).
- Variax Pickup Positions confirmation applies angle and position in one
  Undo step and auditions through the normal working-buffer path. A held
  fake verifies pointer and keyboard confirmation, full and difference
  sends, and zero sends on browsing, no-op, Cancel, or Escape. Native Follow
  observations remain tracked in [#202](https://github.com/guirossibrum/VariaxWorkbench/issues/202)
  and [#275](https://github.com/guirossibrum/VariaxWorkbench/issues/275)
  ([#400](https://github.com/guirossibrum/VariaxWorkbench/issues/400)).
- The Workbench HD desktop tab and `preset inspect FILE` share the read-only
  WB2P, WB2K and WB2B name preview. The adaptive layout replaces the HD500X
  desktop tab and its discovery entry. The HD500X CLI remains available ([#524](https://github.com/guirossibrum/VariaxWorkbench/issues/524)).
- Workbench HD Device Info and `workbench-hd device-info` use shared passive
  inventory to show one unambiguous known interface. Guitar identity, model
  and firmware stay unavailable without a verified HD route; multiple
  interfaces remain unselected. Rescan uses shared detection, and fake-backed
  checks cover detection, model labels and interface artwork ([#537](https://github.com/guirossibrum/VariaxWorkbench/issues/537)).
- Workbench HD loads a local factory bundle for read-only GUI and CLI preview.
  Tests cover CLI dispatch and a synthetic 12-bank, 60-slot desktop preview
  alongside an explicit editable opening of the same bundle
  ([#529](https://github.com/guirossibrum/VariaxWorkbench/issues/529)).
- Workbench HD asks before saving the cached baseline and user tunings at
  quit. The desktop and CLI share atomic non-overwriting publication and
  per-file results. Synthetic tests cover decline, missing or invalid sources,
  occupied paths and partial failure
  ([#529](https://github.com/guirossibrum/VariaxWorkbench/issues/529)).
- Workbench HD opens editable WB2P, WB2K and WB2B drafts in the desktop and
  CLI. Each preset keeps its own Undo, Redo, undoable Revert and unsaved state.
  Offline tests cover rendered words, a desktop slider drag and close prompt,
  slot selection, the Save As notification and redacted action logging
  ([#525](https://github.com/guirossibrum/VariaxWorkbench/issues/525)).
- Workbench HD opens and saves presets, banks and bundles offline through the
  shared picker and matching CLI commands. Save As preserves the source and
  publishes a new file atomically. Synthetic tests cover lossless parameter
  patches, retry after failed publication and typed action logs ([#527](https://github.com/guirossibrum/VariaxWorkbench/issues/527)).
- File and folder dialogs use a shared non-blocking picker across the shell,
  and family editors. Fake picker tests cover pending results and
  cancellation; the 60-second Hyprland and native platform checks remain
  pending ([#584](https://github.com/guirossibrum/VariaxWorkbench/issues/584)).
- Workbench HD Upload All samples the host-local calendar once and uses the
  statically traced Windows and macOS 2.15 basename rules. Fake-transport tests
  cover reopened backup bytes, local date rollover, repeated local time,
  atomic non-overwriting creation and continued commit after clock or file
  errors. Upload Selected bypasses the clock and backup. The native upload
  route remains unavailable
  ([#527](https://github.com/guirossibrum/VariaxWorkbench/issues/527)).
- The Workbench HD 12-by-5 librarian supports selection, Select All, and
  offline copy and paste with per-slot history. “Modified from original”
  compares the row with the loaded file revision and “Unsaved” tracks changes
  since the last save. Synthetic desktop and CLI tests cover clipboard edits
  and lossless Save As ([#528](https://github.com/guirossibrum/VariaxWorkbench/issues/528),
  [#411](https://github.com/guirossibrum/VariaxWorkbench/issues/411)).
- The PODxt Live editor can queue one Undo behind an in-flight direct edit when
  the retained receiver proves the snapshot and attachment. Fake transport
  tests cover completion, cancellation, stale state and prior history; this
  completion is not device readback. Owner desktop acceptance remains open
  ([#317](https://github.com/guirossibrum/VariaxWorkbench/issues/317)).
- Three Guitar XT profiles record file and identity targets, tone members,
  static USB IDs, Java firmware floors, banks and capabilities. Five offline
  tests cover profile data, refusal of deferred IDs and fake admission.
  PODxt Live 3.01 is the only verified editor identity
  ([#482](https://github.com/guirossibrum/VariaxWorkbench/issues/482),
  [#499](https://github.com/guirossibrum/VariaxWorkbench/issues/499)).
- Synthetic PODxt and PODxt Pro attachment checks cover member and USB-ID
  refusal, detach, checked-close failures and no traffic after close. The
  Live-only probe still rejects both. No native desktop or Pro route is
  established ([#487](https://github.com/guirossibrum/VariaxWorkbench/issues/487)).
- Shared Guitar XT current and addressed reads match the selected member.
  Five offline tests cover desktop PODxt and Pro fake transcripts, the 299
  valid addresses and out-of-range requests, zero-based Program Change,
  pack-mask parsing and preserved Live firmware admission
  ([#484](https://github.com/guirossibrum/VariaxWorkbench/issues/484)).
- Desktop PODxt and Pro working-buffer sends and staged stores use the
  selected Guitar XT member. Six fake-transport tests cover exact frames,
  Amp Setup slot substitution, store ACK/refusal/timeout, cancellation,
  foreign members and Live-only linked fields. XT and Pro native writes
  await route and firmware verification ([#485](https://github.com/guirossibrum/VariaxWorkbench/issues/485)).
- Offline desktop PODxt and Pro tones use their file target to hide the
  Live Variax panel and Amp/Comp footswitch assignment. Two synthetic
  tests cover the three layouts and the shared file command controls
  ([#486](https://github.com/guirossibrum/VariaxWorkbench/issues/486)).
- Offline PODxt Pro files offer the FX Loop switch at the end of the signal
  chain with sourced artwork and the same Boolean file edit in the CLI.
  Synthetic tests cover selector 786438, CC 107 values 0 and 127, Pro undo,
  and desktop and Live refusal ([#486](https://github.com/guirossibrum/VariaxWorkbench/issues/486)).
- Mixed PODxt Live and PODxt/PODxt Pro collections have a metadata-only GUI and CLI browser; synthetic checks retain the editable parser rejection and block writes and preview ([#29](https://github.com/guirossibrum/VariaxWorkbench/issues/29)).
- PODxt Stomp, Mod, Delay and Reverb percent-formatted controls clip finite typed values to the original 0–100 range in GUI and CLI; association controls retain their own domains ([#572](https://github.com/guirossibrum/VariaxWorkbench/issues/572)).
- PODxt A.I.R. Room Level clips finite typed percentages to the original 0–100 range in GUI and CLI, preserving other synthetic tone bytes ([#572](https://github.com/guirossibrum/VariaxWorkbench/issues/572)).
- PODxt amp Drive, Bass, Mid, Treble, Presence and Channel Volume clip finite typed percentages to the original 0–100 range in GUI and CLI; synthetic files retain other bytes ([#572](https://github.com/guirossibrum/VariaxWorkbench/issues/572)).
- PODxt volume-pedal minimum clips finite typed percentages to the original 0–100 range in both GUI and CLI; synthetic files and rendered controls cover the endpoints ([#572](https://github.com/guirossibrum/VariaxWorkbench/issues/572)).
- Bass PODxt Live individual tones can be translated into untitled PODxt Live drafts with a translation warning; offline fixtures cover model substitutions, both delay/reverb branches and wrong-target refusals. Editor imports apply legacy repair rules and PODxt Live map normalization; synthetic Java-oracle and cross-reader save checks cover the known projection ([#605](https://github.com/guirossibrum/VariaxWorkbench/issues/605), [#606](https://github.com/guirossibrum/VariaxWorkbench/issues/606)).
- Bass PODxt Live tones selected from synthetic `.l6c` and `.vwb` collections open as translated copies after two optional warnings; GUI and CLI preserve the original collection ([#608](https://github.com/guirossibrum/VariaxWorkbench/issues/608)).
- PODxt bundle browsers save to the named source, provide non-overwriting Save As and match the original close and focus choices; offline GUI and CLI checks cover those paths ([#611](https://github.com/guirossibrum/VariaxWorkbench/issues/611)).
- PODxt collection empty-folder create/delete and last-folder replacement match the original librarian; the Line 6 Edit Java reader reopens synthetic `.l6c` and `.vwb` copies with existing tones and even unknown chunks preserved ([#29](https://github.com/guirossibrum/VariaxWorkbench/issues/29)).
- PODxt Live collection folder naming accepts nonempty space-only names in the GUI and CLI; synthetic save and reopen checks cover preserved UTF-16 bytes and original ASCII-space decoding ([#29](https://github.com/guirossibrum/VariaxWorkbench/issues/29)).
- PODxt editor New collection opens an unsaved empty Tone Locker collection; the distinct starter action retains its one-tone document. Offline GUI and CLI tests cover both routes and first-save cancellation ([#29](https://github.com/guirossibrum/VariaxWorkbench/issues/29)).
- PODxt New Tone matches the original starter's 128 encoded controller bytes:
  the legacy Variax family uses Don't Control, and hidden reverb pre-delay is
  preserved without adding a knob. Offline tests cover GUI and CLI creation and
  file round trips ([#29](https://github.com/guirossibrum/VariaxWorkbench/issues/29)).
- PODxt library delete refuses locked-only selections before publishing; mixed and unlocked folder deletions retain their prior behavior ([#29](https://github.com/guirossibrum/VariaxWorkbench/issues/29)).
- PODxt homogeneous fixed bundles support offline creation and deletion of empty banks, preserving existing tone records and unrelated chunks ([#29](https://github.com/guirossibrum/VariaxWorkbench/issues/29)).
- PODxt offline model selection uses the remembered observed pack mask, offers unavailable models after available ones, and substitutes the original fallback on an unavailable request. Synthetic coverage checks all catalog choices across 16 masks ([#29](https://github.com/guirossibrum/VariaxWorkbench/issues/29)).
- PODxt fixed-bank same-bank single-tone librarian moves share the checked file-editor reorder, with synthetic byte-preservation and rejection coverage ([#29](https://github.com/guirossibrum/VariaxWorkbench/issues/29)).
- Offline PODxt Delay Heads, Bits, Stomp SYNWAVE both Stomp Harmony controls and Whammy Heel/Toe emit typed outcomes and share checked edits with the CLI; synthetic tests cover byte preservation and non-finite refusal ([#29](https://github.com/guirossibrum/VariaxWorkbench/issues/29)).
- Delay Heads on both admitted models uses the source fuzzy-low choice for GUI and CLI display while preserving the raw word until an explicit edit; offline tests cover boundaries and last-matching value-word preservation for both, including Echo Platter ([#29](https://github.com/guirossibrum/VariaxWorkbench/issues/29)).
- Delay Bits on model `0x0202000d` shares that display lookup, including ambiguous ties; offline GUI and CLI tests cover cancellation and explicit choice without implicit writes ([#29](https://github.com/guirossibrum/VariaxWorkbench/issues/29)).
- Stomp SYNWAVE uses the shared fuzzy-low display over its eight source keys, with ties identified and raw bytes preserved until explicit edits; offline tests cover GUI and CLI paths ([#29](https://github.com/guirossibrum/VariaxWorkbench/issues/29)).
- Both Stomp Harmony selectors display their distinct source fuzzy-low labels or ambiguity while retaining raw bytes through GUI staging and CLI inspection ([#29](https://github.com/guirossibrum/VariaxWorkbench/issues/29)).
- Offline PODxt Whammy Heel/Toe inspection shows the source-derived integer labels alongside existing normalized controls and mapped CLI values; formatting does not change the stored words ([#29](https://github.com/guirossibrum/VariaxWorkbench/issues/29)).
- PODxt file-edit help identifies both amp-default flags as compatibility no-ops; a synthetic CLI comparison checks that each preserves all bytes outside the selected amp model ID ([#29](https://github.com/guirossibrum/VariaxWorkbench/issues/29)).
- PODxt, PODxt Pro and PODxt Live individual IFF files retain their target,
  version and opaque bytes through offline saves. Five synthetic offline
  tests cover tone and setup round trips, GuitarPort compatibility, invalid
  targets, session saves and explicit CLI translation to Live
  ([#483](https://github.com/guirossibrum/VariaxWorkbench/issues/483)).
- Workbench HD 2.15 WB2K banks and WB2B bundles preserve header and preset
  bytes and save new copies atomically. Six offline tests cover a byte-for-byte
  12-bank, 60-preset synthetic round trip, malformed files and destination
  preservation ([#521](https://github.com/guirossibrum/VariaxWorkbench/issues/521)).
- Workbench HD host rendering matches the #504 offline oracle for all 65,520
  words across 60 factory presets, including the four flagged bodies that
  retain their EQ. The Rust writer uses supplied model assets and has no
  guitar model byte input ([#523](https://github.com/guirossibrum/VariaxWorkbench/issues/523)).
- Workbench HD 2.15 WB2P file reader extracts PINF, grouped PARM records and
  the optional INAM name. Five offline tests cover field decoding, malformed
  lengths, and all 60 presets in a synthetic 12-by-5 bundle ([#520](https://github.com/guirossibrum/VariaxWorkbench/issues/520)).
- Workbench HD Strings and disconnected dialog shells expose typed navigation
  with CLI coverage. Synthetic level dialog fixtures exercise fake read, edits,
  OK, Cancel and checked release; the simulation-only CLI uses the same typed
  actions. Synthetic tuning fixtures cover `0x1B` reads, local multi-selection,
  guitar-to-user copy, rename, delete and checked fake release, with typed GUI
  and CLI actions. Synthetic Pitch FX controls cover the 16 traced pitch
  examples, locks, pitch `0x43` frames and ordered pitch/mix transcripts.
  Synthetic mix frames use the traced 12-word encoding from [#559](https://github.com/guirossibrum/VariaxWorkbench/issues/559). No native route is admitted. The shared offline user tuning list loads from app data and, with quit consent, saves using checked atomic replacement and a preserved original ([#534](https://github.com/guirossibrum/VariaxWorkbench/issues/534)).
- Workbench HD 2.15 tuning streams read and write LIST/TUNE, preserving the
  six stored ALTT float bit patterns. Six synthetic offline tests cover
  round-trip, slot mapping and malformed streams ([#522](https://github.com/guirossibrum/VariaxWorkbench/issues/522)).
- The offline Workbench HD tuning collection codec reads FORM/WBAT with two
  raw target words and ordered LIST/TUNE records. Seven synthetic tests cover
  version handling, malformed framing, and exact round-trip bytes derived
  from the original writer trace. Original-app byte equivalence remains
  unverified and is outside the owner-approved closure scope
  ([#529](https://github.com/guirossibrum/VariaxWorkbench/issues/529)).
- Workbench HD 2.15 model bytes select the Device Info label, eleven editor
  tuning knob names and twelve editor bank names. Five offline fixture tests
  cover bytes 0–7, the fallback and dated backup model labels ([#526](https://github.com/guirossibrum/VariaxWorkbench/issues/526)).
- Editor documents clean up failed
  atomic saves. The next save removes older app-owned staging files in its
  destination directory, while other active saves keep theirs (#539).
- Variax editor: live audition, preset selection, Write, Sync, bank-name
  store, Read unmodified, Follow, Refresh, Send Edit Buffer, Get Edit
  Buffer playback, Refresh and Sync playback, librarian audition and Save
  Backup Bundle (#450, #460, #461, #463). Editor Write, Sync and
  working-buffer audition on macOS are still pending.
- macOS Variax Follow retries a silent startup identity on the held PODxt
  link. Scripted checks cover verification, live editing and preset selection
  on that link (#511). Hardware verification is pending.
- Fake Variax Follow tests cover three selector events 60 ms apart, listener
  yield and an in-flight selection, including the rendered model, slot, body
  art and panel. The owner-reported Build 1064 mismatch still needs a physical
  retest ([#315](https://github.com/guirossibrum/VariaxWorkbench/issues/315)).
- Variax String Volume read, temporary edit and store (#206, #461).
- Closing a device tab during a library read offers to stop the read, waits
  for checked release and then handles unsaved changes; queued reads cancel
  without starting once closing is confirmed. Fake sync and Follow fixtures
  cover both families and an unverified guitar; native owner retest remains
  open (#586).
- The six-string Variax tuning panel uses the original fretboard artwork in a
  compact band. Offline render fixtures cover three window sizes at 1× and 2×,
  including a string-lane click; native owner acceptance remains open (#415).
  Twelve-string controls retain their previous layout pending #592.
- Fake CLI and held-editor transcripts cover both Variax Alternate Tuning toggle directions. With a tracked buffer, Workbench 1.75 sends a muted difference when words change, then one unmuted full program. [#685](https://github.com/guirossibrum/VariaxWorkbench/issues/685)
- Variax tuning value edits send live only while Alternate Tuning is on (#459).
  One fake PODxt fixture verifies that shared Write to Device and Sync uploads
  retain all six edited shifts while the Enable byte stays off.
  CLI live-edit and live history also skip disabled-tuning-only changes.
  Offline tests cover the skip and the full upload when tuning is enabled (#514).
- CLI librarian Cancel restores the retained Variax working buffer (#518).
  Fake transport verifies the full upload after successive auditions with a
  different open document, the typed restore event, and refusal on another route.
- Variax Follow offers Save, Discard or Cancel for an unsaved standalone
  model at either destination sync state. Paired offline fixtures verify
  that accepting a clean slot sends nothing, accepting an unsynchronized
  slot replays its draft, and Cancel keeps the open model and restores its
  working buffer. Checked release is covered offline (#469). Close and Sync
  list modified positions from shared per-slot session copies (#453, #469).
- CLI Variax Follow reports baseline download progress and offers the shared
  Save, Discard or Cancel choice for a dirty standalone model. An offline
  rapid-selection test verifies that Cancel retains the last applied slot
  and logs it alongside the rejected destination ([#519](https://github.com/guirossibrum/VariaxWorkbench/issues/519)).
- PODxt editor: current tone, channel recall, edit buffer, targeted sends,
  Amp Setup save, tone and replacement stores, Locker Sync, Tone Locker and
  per-channel draft replay with the single-frame `03 74` path (#450, #452).
  Notification reads are enabled and not yet confirmed on the rig.
- PODxt Live CLI Follow can replay an addressed draft (#517). Fake Linux and
  macOS routes verify one working-buffer frame for the dirty slot, clean
  physical selection without an echo, consent, cancellation and checked release.
- Undo, Redo and Revert in the Variax and PODxt editors (#448).
- CLI equivalents of those actions, behind the same switches and
  confirmations.
- Offline Variax CLI Undo, Redo and Revert keep the selected slot in
  downloaded or imported libraries, matching the editor (#516).

Connections and startup:

- macOS startup publishes PODxt readiness after checked interface release while
  guitar discovery continues; transient guitar framing loss retains the editor
  as unverified in offline fixtures. Native acceptance remains open (#310).
- New logs, reports, copies and exports use `Documents/Variax Workbench/`. Diagnostics also lists sessions in the previous log folders. Backups use `Documents/Rig Check/backup/` ([#707](https://github.com/guirossibrum/VariaxWorkbench/issues/707)).
- [#538](https://github.com/guirossibrum/VariaxWorkbench/issues/538) retains the default backup folder.
  The startup offer repeats when no verified library backup remains,
  unless the user skipped that family. Offline tests cover both families,
  missing or damaged backups, and recorded custom backup folders.
- [#512](https://github.com/guirossibrum/VariaxWorkbench/issues/512) groups verified Variax and PODxt Live libraries in one first-launch backup dialog. The app remembers the choices, offers a newly verified family later, and shows progress, results and saved folders in the dialog and Device Check. Stores do not require a library backup (#470).
- [#515](https://github.com/guirossibrum/VariaxWorkbench/issues/515) shares the desktop startup backup offer across CLI status and current reads, PODxt diagnostics, standalone and editor-session download, guided Device Check, tuner and Follow including draft replay. Guided checks offer each family after its verified stage. Stream Skip and defer continue on the same verified link, and accepted backups start after checked release. Standalone PODxt selection, recall, review and backup verification offer the same backup after checked release. Standalone edit, stage, Try Current Tone and both PODxt stores also offer it after their normal verification and release. Direct Tone Locker slot reads and successful explicit slot reverts offer it after checked release of the verified PODxt attachment.
- [#655](https://github.com/guirossibrum/VariaxWorkbench/issues/655) makes Device Check name the USB collector in absence and unreadable results. Offline tests cover Linux, macOS, Windows and the generic metadata source.
- PODxt library before the linked Variax library (#457). Build 778 is one
  macOS session of that order, not acceptance.
- macOS startup identity reused for paired idle checks (#458). The missing
  first reply on the owner's Mac is still unexplained.
- Attachment presence during Follow, including the macOS route (#456). Fake held and passive links exercise the 500 ms check, one same-open resend, loss and a replug hint requiring verification (#565). Owner hardware checks on macOS and Linux remain pending.
- DSP bypass during automatic, connection Sync and manual Variax Refresh;
  backup-to-file reads keep DSP active (#454). Audible behaviour is pending.
- Native route capabilities: each connection names its route, and shared
  workflows ask the route what it supports (#442).
- Workbench HD host policy is available through the shared route query
  ([#530](https://github.com/guirossibrum/VariaxWorkbench/issues/530)). Six
  offline tests cover the original Variax USB Interface, POD HD and Helix
  rules, including exact slices and pacing for a synthetic 6,572-byte buffer.
  Workbench HD remains offline.
- Workbench HD identity and program selection have offline transport coverage
  ([#531](https://github.com/guirossibrum/VariaxWorkbench/issues/531)). The
  fake must identify as `0x70005` before the setup and model query. Slot
  selection publishes after the route-specific program change and its 500 ms
  settle. Rendered editor row and CLI `--slot` tests exercise the same
  selection with an injected verified guitar and retain the previous draft
  selection on a failed send. Normal file editing remains offline.
- The shared header contains app-wide actions; family actions sit in their
  editor toolbars. Headless geometry checks cover a single shared row at 960 px
  and stable tab position across families; native layout retest remains
  pending ([#455](https://github.com/guirossibrum/VariaxWorkbench/issues/455)).
- PODxt places its audio notice in the toolbar and uses the footer for the
  existing editor status; shared document notices use normal-size inline text.
  Native PODxt and Variax header retesting remains pending
  ([#585](https://github.com/guirossibrum/VariaxWorkbench/issues/585)).

Other:

- Workbench recording was removed under the [owner decision for #702](https://github.com/guirossibrum/VariaxWorkbench/issues/702). Record in your DAW using the operating system’s device support.

- HD500X has file and static evidence.

## Documentation

- [#619](https://github.com/guirossibrum/VariaxWorkbench/issues/619): offline lane checks use the SSD-safe check script; local owner builds stage compilation on Storage or tmpfs.

- [#589](https://github.com/guirossibrum/VariaxWorkbench/issues/589) indexes top-level scripts and checks inventory completeness offline.

- [#466](https://github.com/guirossibrum/VariaxWorkbench/issues/466) consolidates
  the [session log reference](session-log.md), [archived Rig Check design](archive/rig-check/guide/design.md),
  and [macOS PODxt USB notes](research/podxt-macos-usb.md). The retired
  coordinator roles are in the [archive](archive/roles/).

## Test builds

Cargo test builds refuse every native device entry point, and a guard test
drives each registered device command with full consent and expects that
refusal (#471). Release packaging selects its features explicitly and keeps
the native routes.

## Gates and switches

Gates G1–G3 and G5–G7 are open; there is no G8 constant. Firmware install and reset
stay out of scope. Every path still goes through its gate and its own
compile-time switch, with no environment or command-line override. The
[switch state](switch-state.md) page is generated from the code and a test
fails if any page states a switch wrongly (#462).

## Still open on the hardware ledger

- PODxt-linked Variax channel recall over USB (the 5B/1B round trip).
- The wrapped F-Spank model edit, which did not change either device
  on the 2026-11-23 route.
- The Variax-control release, which did not clear the EDIT page.
- Gate-threshold display scaling, and Wah Position restore from a
  nonzero start.

- PODxt tone names and metadata update the working tone as valid text is entered. Device Locker slot Rename uses an explicit accept or cancel dialog and rejects an empty name in the desktop and session CLI. Offline headless coverage checks selection, focus, undo, invalid input and the dirty close prompt. [#316](https://github.com/guirossibrum/VariaxWorkbench/issues/316)

- PODxt Live diagnostics groups the playing-tone and saved-slot Store actions, with separate preparation and typed destination confirmations. [#316](https://github.com/guirossibrum/VariaxWorkbench/issues/316#issuecomment-7441444443)
