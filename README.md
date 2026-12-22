# Variax Workbench

Variax Workbench is an independent Rust app for editing Line 6 Variax guitars
and POD processors. The goal is to bring preset editing, libraries, backups,
recording, and device maintenance into one app that can work offline.

The first target is a Variax 600 connected by VDI to a PODxt Live on Linux.
Offline alpha packages are available to build for Windows and macOS. The
Windows hardware connection is untested. One macOS owner session completed
library sync; broader macOS acceptance is still open. [Product vision](docs/product-vision.md)

## Rig 1 status

Rig 1 is a Variax 600 connected by VDI to a PODxt Live on Linux.

- [x] Edit Variax presets offline and save copies.
- [x] Edit PODxt Live tones offline and save copies, including model-pack selection using the remembered pack mask.
- [x] Discover and identify both devices on the Linux rig.
- [x] Read current Variax settings and a complete current preset program
  through the PODxt Live. Settings and the full program are separate reads.
- [ ] Record PODxt Live USB audio to WAV. The recorder currently accepts
  synthetic audio and WAV files offline ([#98](https://github.com/guirossibrum/VariaxWorkbench/issues/98)).

The hardware gates cover G1 discovery, G2 identity, G3 current settings,
G4 audio capture, G5 full backup reads, G6 working-buffer writes and G7
stored writes or restore. The [generated switch state](docs/switch-state.md)
shows current gate and path availability. Route capabilities, consent and
the [hardware gate notes](docs/hardware-gates.md) also apply.
See [verified status](docs/status.md) and the [roadmap](docs/roadmap.md)
for evidence and pending hardware verification.

## License

The project's original source code and documentation are available under the
[MIT License](LICENSE) to the extent the project can grant those rights.
You may cite, quote, or paraphrase the project's public original documentation.
Include the copyright and MIT permission notices with copies or substantial
portions of the licensed material.

Third-party material retains its own rights and license terms. The project
grant excludes upstream code, Line 6 artwork and logos, vendor firmware and
extracted files, and protected third-party content in repackaged model data,
tables, screenshots, captures, presets, or fixtures. Preserve existing
third-party notices. See the source records for [USB dependencies](third_party/usb/SOURCES.md),
[UI artwork](assets/ui/SOURCES.md), [Workbench HD artwork](assets/ui/workbench-hd/SOURCES.md),
and the [Variax model library](assets/variax-models/SOURCES.md).

## Screenshots

Earlier captures from floating windows using test presets with device discovery disabled.

| Start screen | Variax editor |
| --- | --- |
| ![Offline start screen with file and device-family choices](docs/images/start.png) | ![Variax editor showing an example model and its pickups](docs/images/variax.png) |
| **PODxt editor** | **Device check** |
| ![PODxt Live editor with a built-in example tone](docs/images/podxt.png) | ![Device check before starting a check](docs/images/device-check.png) |

## What works today

- **Unsaved changes.** Closing an editor lists that tab’s pending edits. Quit
  lists all affected tabs, including live working-buffer edits. Keep editing
  preserves pending drafts.
- **Offline CLI.** Run `variax-workbench --help` for commands. Inspect or save a
  renamed copy of an original Variax electric preset or a PODxt, PODxt Pro, or
  PODxt Live tone. Use `podxt convert-to-live` to create a Live-target copy.
  Opening a Bass PODxt Live tone in the editor translates it into a new PODxt
  Live draft, including when selected from a collection. Older PODxt files
  receive the original editor's version-dependent repairs on import ([#606](https://github.com/guirossibrum/VariaxWorkbench/issues/606)).
  Use `variax-workbench variax --help` to edit tuning and pickups, manage tuning
  presets, convert verified backups, and export HTML model lists.
  Use `variax-workbench podxt --help` to edit and copy PODxt Live tones,
  manage banks and collections, browse verified backups, and export tone lists. Mixed PODxt/PODxt Pro and PODxt Live collections can be browsed read-only.
  Run `variax-workbench session` to edit Variax and PODxt Live files across
  tabs with undo, redo, Variax clipboard, PODxt settings swaps and explicit
  close decisions. Inspect verified captures and preview Tone Locker transfers
  from saved backups.
  Inspect Variax editor panels, preferences, local firmware archives and
  HD500X descriptors. Diagnostics prints Help links and repository details
  and can copy a saved session log or sanitized Device Check report.
  `variax-workbench gui` opens the desktop app and can save a screenshot in
  GUI builds. [CLI user guide](docs/reference/cli.md) · [CLI coverage](docs/cli-coverage.md).
- **Device CLI.** List observed units and check connected identity and firmware.
  On supported routes, read Variax settings or the PODxt Live current tone,
  back up either library, download editor libraries, and review or confirm
  PODxt Live channel recall.
  PODxt startup refresh can resolve a dirty session file before reading the
  device's edited state.
  Read PODxt Live diagnostic globals, installed packs, and the current tone.
  Review the playing PODxt tone for storage and verify a library backup.
  Preview or explicitly edit PODxt Live controls with checked read-back. Use
  `device edit-session podxt` to Apply staged controls together, restore the
  playing snapshot or discard local drafts.
  On Linux and macOS, request or cancel a pending Undo while a direct edit is sending.
  Stream Variax or PODxt Live Follow events and PODxt tuner samples with
  explicit consent. On Linux, reload saved Variax models and bank names
  independently into a new library copy. Use `podxt device-locker` in a session to stage, preview and queue
  saved PODxt slots. PODxt stores and Locker Sync, Variax session live editing,
  and Variax Write and Sync share the desktop's switches. Hardware verification is pending.
  [Device reads](docs/cli-coverage.md#device-reads) ·
  [Live edits](docs/cli-coverage.md#live-edits) ·
  [Device stores and Variax library actions](docs/cli-coverage.md#stores) ·
  [Follow and tuner](docs/cli-coverage.md#follow-and-tuner).
  See the [Variax recall commands](docs/cli-coverage.md#recall) for their
  current prerequisites and hardware test status.

- **Variax editor.** Edit models, pickups, wiring, and tuning. The Tone Locker
  browses local files, opens multiple bundle and collection windows, and moves
  or copies groups of banks and models. Use Edit for multi-step Undo, Redo
  and Revert to original. A connected restore updates the guitar working
  buffer before the editor shows the restored model.
  New tabs start with your
  latest complete download, factory presets from a selected firmware archive,
  or an empty editor. A verified Variax 3.10 archive also supplies a read-only
  selector reference for the ten fixed model banks. The editor and Rig Check
  include a [model library](assets/variax-models/SOURCES.md) for rendering programs. The
  editor also uses it to offer standard pickup positions offline. Follow
  shows physical tone movement and updates the editor tone position when the
  preset saves it. Clip and DSP overload have separate notices. Read unmodified
  reloads saved models and bank names from a verified guitar library on Linux
  and macOS.
- **PODxt editor.** Verified connections open on the playing tone, with saved
  channels beside the stage. The stage, file editor and Tone Locker offer
  Undo, Redo and Revert to original. On a proven retained connection, Undo can
  wait for an in-flight control edit and be canceled before the restore. Verified
  edits are retained as per-channel session drafts. Clean channel switches play the saved tone. Returning to an edited
  channel auditions its retained draft, with native verification pending.
  The paired Linux and macOS USB routes can reuse downloaded settings while the
  same receiver covers the
  library, with an addressed check when that evidence expires. A tone or FX
  setup saved on the PODxt refreshes its librarian name after 2.5 seconds.
  Offline, the editor opens a remembered library backup or a labelled default. Edit amp, cab, and effect settings and save copies.
  Open Tone Locker to browse local files and the PODxt Live tones and setup
  banks side by side, including imported library backups offline. Open multiple
  bundle and collection browsers and drag groups between compatible libraries.
  Browser Save updates its opened file. Save As can replace an eligible destination after confirmation.
  New collection opens an empty library; New starter collection includes one tone.
  On a supported connection, the Tuner toolbar button or Ctrl/Command+T
  opens the Digital and Analog tuner.
- After a verified PODxt reconnect, the app reads the playing tone and keeps
  unsaved edits as session drafts.
- **Workbench HD offline editing.** Open WB2P presets, WB2K banks and WB2B
  bundles. Copy and paste presets within the 12-by-5 librarian. Edit presets
  with Undo, Redo and Revert, then save a new copy.
  Device Info shows a single known interface detected through passive USB
  inventory; guitar identity and firmware require a verified HD connection.
  The Strings view shows available preset values; its disconnected dialog
  previews do not change guitar settings. User alternate tunings can be
  edited offline and saved in the app's data folder on quit. The CLI can simulate String Levels,
  Alternate Tunings and Pitch FX without a device using `workbench-hd simulate-levels`,
  `workbench-hd simulate-tunings` and `workbench-hd simulate-pitch-fx`.
  A new tab lists the local factory bundle in read-only mode. Run
  `workbench-hd --help` for the matching CLI commands. See the
  [factory bundle setup](docs/reference/cli.md#workbench-hd-factory-bundle). The
  app asks before [saving session files on quit](docs/reference/cli.md#workbench-hd-session-files-on-quit).
- **HD500X files (CLI).** The CLI inspects, extracts, edits and saves file copies.
  Only a few settings on nine effect models can be edited.
  The [HD500X CLI session](docs/cli-coverage.md#hd500x-offline-session-adoption)
  keeps drafts and staged choices open across commands.
- **Device connection.** Linux detection and device tabs have been tested on
  the Variax 600 and PODxt Live. Passive USB discovery also lists other Line 6
  products as unsupported; Windows discovery is untested on hardware.
  Startup downloads verified device libraries
  automatically. A verified paired relay can find a guitar connected later,
  download its library, and reuse that library after a verified return in the
  same session. The guitar temporarily switches presets during its first
  download. One macOS owner session (Build 778, 2026-11-30) completed the PODxt
  library sync and the following Variax sync; that is not full macOS
  acceptance. After a stable successful sync, the shared shell opens the
  device editor while other downloads continue; an editor already in use keeps
  focus.
  Home groups verified connected devices and other supported devices into
  cards, with live and offline editor actions for each connected device.
  Offline editing is available from the splash and from Home.
- **Editor Help and preferences.** Open Help → Help for family topics and
  keyboard shortcuts. Preferences remembers each editor's default author,
  home folder and double-click behavior. Use Window to show or hide Tone Locker.
- **Session diagnostics.** Open Help → Help → Diagnostics to see the current session
  log and minimum level, open its folder, or export a copy. [Log locations](docs/session-log.md).
- **Rig Check.** Rehearse the checks in Practice or run the guided checks on a
  supported rig. Recover eligible skipped checks from the current run's history.
  Open a saved report at launch to continue a compatible run
  after verifying its starting state and backup evidence. New reports and evidence
  go to `Documents/Rig Check/report/`. Browse earlier reports from the
  launch screen.
  The Workbench CLI can run Practice, start or continue a Real run, and read or copy reports.
  [Rig Check CLI](docs/cli-coverage.md#rig-check).
- **Backups.** Select connected devices in the first-launch offer or start a
  backup from Device Check. Both default to `Documents/Rig Check/backup/`
  and show progress and the saved folder. Full
  Variax 600 backups and PODxt Live library backups have been tested on hardware.
- **Live reads and edits.** Device check has read current settings on both
  devices. PODxt Live edit-buffer changes have been tested in owner-run tools.
  A complete Variax preset program can be read through the PODxt Live.
  The desktop and CLI can read Variax working-buffer settings through the
  PODxt Live USB route on Linux and macOS. The standalone Line 6 Variax USB
  Interface (0e41:534d) is also available on Linux and macOS, with hardware
  testing pending. Use `device list` and the Variax unit ID to select it in the
  CLI.
  The desktop can audition working-buffer edits on supported connections and
  select saved Variax presets. Send Edit Buffer, Get Edit Buffer playback,
  Refresh playback, librarian audition and Save Backup Bundle are available on
  supported routes. Tuning edits send live only while Alternate tuning is on.
  Hardware verification is pending. [Verification status](docs/status.md)
- **Saving to the guitar.** Variax preset stores have been tested on hardware
  with an owner-run tool: a rename, a restore, a factory preset, and a preset
  edited in this app (with alternate tuning), each read back byte for byte.
  The editor offers preset Write to device, Sync and bank-name writes. The app
  offers an optional library backup. Stores do not require one.
  Those editor store paths are untested on hardware.
- **Recording.** Try the recorder with synthetic audio or a WAV file and save
  a take from the desktop or CLI. This workflow is offline only.
  [Recording CLI](docs/cli-coverage.md#recording).

## Coming next

- Restore a full Variax backup to the guitar.
- Bring more live guitar and POD workflows into the editors.
- Validate USB recording and playback on Linux.
- Extend device and platform support.

## Known limitations

- Use **Refresh guitar** after connecting or disconnecting the VDI cable if
  the app misses the change.
- The PODxt Live cannot relay large guitar replies. Full program backups use
  smaller reads.
- Reads through the PODxt Live occasionally lose a byte. The app rejects the
  damaged reply and retries it.
- The native Windows app and its hardware connection remain untested. One
  macOS owner session (Build 778) completed library sync and presence checks;
  broader macOS acceptance, including editor Write and Sync, is still open. [macOS packaging](docs/guides/macos-package.md) · [Windows packaging](docs/guides/windows-package.md)
- Live audio and firmware installation are unavailable.

## Safety

**Experimental software. Use entirely at your own risk.** This independent,
reverse-engineered project uses AI assistance and has no affiliation with Line 6
or Yamaha. It is provided as is, without warranty or support. Errors may cause
data loss, unsafe audio output, or permanent damage to connected equipment.
Tests and backups cannot guarantee safe operation or recovery. The project
promises no recovery service or continued maintenance. To the extent allowed
by law, the authors and contributors disclaim liability.

Community members with supported equipment can run the
[test cards](docs/hardware-gates.md) and report their results. Development and
automated tests use offline fixtures. Hardware access is disabled for agents.
[Hardware rules](AGENTS.md#hardware-boundary--user-requirement)

## Build and run

With Rust and the Linux build dependencies installed, build and run the offline
editor with the rig unplugged.

```sh
cargo build --no-default-features --features gui --bin variax-workbench-gui
cargo run --no-default-features --features gui --bin variax-workbench-gui -- --display x11
```

Use **Open file** for a preset or **New offline tab** for an editor. The
[Linux packaging guide](docs/guides/linux-package.md) covers dependencies and releases.
For a numbered release build, use the [unified release command](docs/release-build.md).

## Verify

```sh
cargo fmt --all -- --check
cargo clippy --offline --all-features --all-targets -- -D warnings
cargo test --offline --all-features
(cd crates/line6-devices && cargo test --offline --all-features)
```

The offline checks use test data and fake transports. Original-library
comparisons require separately supplied files. [Reference checks](docs/research/reproducing-references.md)

## Project links

[Verified status](docs/status.md) · [Roadmap](docs/roadmap.md) ·
[Parallel work](docs/parallel-work.md) · [Project board](https://github.com/users/guirossibrum/projects/17)
