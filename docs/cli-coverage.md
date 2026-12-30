# CLI coverage

The [CLI user guide](reference/cli.md) covers installation, workflows, exit codes
and the schema for commands offering `--json`. Include schema documentation
and offline golden fixtures when adding a JSON command.

On Linux and macOS, `device list` shows one Variax unit for each standalone
Variax USB Interface. Use its ID with `device status --yes --unit ID` or the
other Variax device commands. Linked PODxt actions require the PODxt Live route.
The standalone route awaits hardware testing.

## Generate the action inventory

Run the following command to generate the Markdown action inventory from the
registry. It works with core-only, GUI-only, and USB builds.

```sh
cargo run --offline --no-default-features --bin variax-workbench -- coverage
```

The summary reports the implemented, pending, exempt and catalogue-only
row counts. Each row names its CLI command, tracking issue or reason.
The parent
[#316](https://github.com/guirossibrum/VariaxWorkbench/issues/316) tracks the
splits that still need a child issue. The owner approved 50 exemptions on
2026-11-29, covering 13 desktop gestures and 37 catalogue capabilities.
[Owner decision summary](https://github.com/guirossibrum/VariaxWorkbench/issues/316#issuecomment-7258731876)

The inventory uses the typed Shell, Device Check, Variax, PODxt, HD500X,
shared widget actions from the
[session log](session-log.md). Gestures, shortcuts, target slots, and argument
values can share a command for the same operation. For example, six tuning
strings can use one command with a string selector. Menu and dialog choices
remain in the inventory so their outcomes can be represented by command
selection, options, cancellation, or explicit confirmation. Logged internal
phases inherit the corresponding workflow. Register user-selectable behavior
through those typed action boundaries, including controls that have no logging
producer yet. Rust's exhaustive matches catch additions to the action types.
The [GUI source guard](#gui-source-guard) adds a review check for code that
can bypass those matches.

Home device cards route their live and offline buttons through the existing
`OpenConnectedEditor` and `OpenOfflineEditor` shell actions. Their matching
CLI workflow is `session`; the card's guitar recovery and detection retry use
the existing `RetryGuitar` and `DetectDevices` actions and their recorded
inventory mappings. The card renderer lives in shared UI code outside the
source guard's scanned directories; its returned actions are dispatched and
redacted by the shell ([#587](https://github.com/guirossibrum/VariaxWorkbench/issues/587)).

The offline device help uses the current shared product profiles, archived
firmware declarations, and capability matrix. The GUI test checks the actual
desktop registration and connected discovery registrations against the
profiles. The selector takes already-eligible logical units. It selects a
single match by family and requires an explicit unit ID when the family has
multiple matches. A Variax connected through a PODxt Live is a separate logical
unit. Device help describes catalogue facts. Connected capability decisions
still require the same verification and admission as the GUI.

```sh
variax-workbench device capabilities
variax-workbench device capabilities podxt
variax-workbench diagnostics log-default-level
```

New device commands must reuse the GUI's family operations, compile-time
switches, `run_if_unlocked` gates, consent and confirmation rules, and typed session logging. Destructive commands must require
explicit confirmation flags. Use fake transports in tests and leave real runs
to the owner.

The Workbench HD branch of the shared Open File action uses the same parser
as `preset inspect FILE`. It prints the format and names from WB2P presets,
WB2K banks and WB2B bundles, with one-based bank and slot positions
([#524](https://github.com/guirossibrum/VariaxWorkbench/issues/524)).
The Workbench HD toolbar's preset, bank and bundle Open and Save As actions
map to the six typed commands in `workbench-hd --help` (#527). Use
`workbench-hd edit FILE … --save-as OUTPUT` to save the current drafts.
The Workbench HD quit consent and decline actions map to
`workbench-hd quit DATA_DIR --yes|--decline` (#529). Both front ends share
the session file writer and report each file outcome.
The Device Info dialog maps to `workbench-hd device-info`; its Rescan maps to
the shared `device list` detection command. HD identity fields remain
unavailable until an HD detection source is connected (#537).
The typed Download all and Cancel actions map to `workbench-hd download-all`.
Fake-backed tests exercise progress, cancellation and checked release. Native
download remains unavailable while the reply contract is under #540.
The HD Send to guitar, Write to slot, Upload all and Cancel upload actions
map to `workbench-hd send-to-guitar`, `write-to-slot --confirm`, and
`upload-all --confirm`. Tests inject an owned fake worker; native send and
store remain unavailable pending #506. Upload All attempts its backup before
the fake transfers, reports backup failure and still attempts the upload.
The first-launch backup action maps to `workbench-hd backup`. It records the
typed Workbench HD backup intent and refuses worker admission until a verified
native download route is available (#560). Broader Workbench HD CLI and
session-log coverage is tracked in
[#535](https://github.com/guirossibrum/VariaxWorkbench/issues/535).

## GUI source guard

`cargo test --offline --no-default-features --test integration gui_cli_parity::` parses the
Rust source in `src/app`, `src/families/*/editor`, `src/rig_check/gui` and
`src/tools`. It checks constructors and use sites for common actionable
widgets, response activation, keyboard input, drag-and-drop and window
dismissal. It compares per-function call counts with the checked-in
[reviewed list](../tests/fixtures/gui-cli-parity-reviewed.txt). The check
includes feature-gated production paths and skips test modules. Formatting,
comments and string contents do not affect the result.

Use the existing typed action helpers or wire the response directly to the
appropriate typed action. If the test prints a changed line, review the new
or moved site against its logging producer and exhaustive CLI mapping.
Update the matching reviewed-list line once that review is complete. Each
entry identifies a source file, function and counts for the calls or fields
seen there. A reviewed site can be a typed producer, an input adapter or a
tracked existing gap. The guard detects changes in those counts. Semantic
changes that keep the same counts, new API names, macro bodies and custom
widgets that handle input internally also need ordinary code review.

## Audit of controls outside the typed vocabulary

The #374 audit follows widget responses through their callers. Existing
shell and editor operations are cross-referenced in the
[session log coverage](reference/session-log-inventory.md#coverage). The controls below include
activation of a panel or menu whose contents already emit typed actions.
Automatic dismissal, focus traversal and private unsubmitted text retain
the existing logging rules.

| Surface | Control found | Typed route and presentation coverage |
| --- | --- | --- |
| Workbench shell | USB details, both the attached-device and passive-device rows | The shared shell renderer records `ShellAction::ToggleUsbDetails` on header activation. |
| Variax editor | Follow error popup | The Variax command helper records `Command::OpenFollowError`. Copy uses the existing `CopyFollowError` action. |
| PODxt file editor | Tones, A.I.R. settings, More tone settings and Tone metadata | The header responses use `PodxtAction::ToggleFileTones`, `ToggleAirSettings`, `ToggleMoreToneSettings` or `ToggleToneMetadata`. |
| PODxt file editor | Delay Heads | `PodxtFileControl::DelayHeads` maps to `podxt edit --choice DELAY_PARAM3 VALUE`; `podxt controls` shows the raw word, its unique fuzzy-low association or ambiguity, and the source choice values. The CLI and dedicated GUI use the same checked setter. |
| PODxt file editor | Delay Bits | `PodxtFileControl::DelayBits` maps to `podxt edit --choice DELAY_PARAM4 VALUE`; `podxt controls` shows the raw word, its unique fuzzy-low association or ambiguity, and source choice values. The CLI and dedicated GUI use the same checked setter for the applicable model. |
| PODxt file editor | Stomp Wave (SYNWAVE) | `PodxtFileControl::StompWave` maps to `podxt edit --choice STOMP_PARAM2 VALUE` for the source-listed SYNWAVE models; `podxt controls` shows the raw word, unique fuzzy-low association or ambiguity, and choices. The GUI and CLI share the checked setter. |
| PODxt file editor | Stomp Harmony | Typed `StompHarmony1M335` and `StompHarmony1457` stage/apply outcomes map to `podxt edit --choice STOMP_PARAM2 VALUE` and `--choice STOMP_PARAM3 VALUE`; `podxt controls` shows raw words and unique fuzzy-low labels or ambiguity. |
| PODxt file editor | Stomp Whammy Heel and Toe | Typed knob outcomes map to `podxt edit --whammy-heel POSITION` and `--whammy-toe POSITION` with normalized positions. CLI inspection also shows the source-formatted label; mapped `--set` values remain separate. |
| PODxt channel sidebar | Secondary-click channel actions menu | Records `PodxtAction::OpenChannelMenu` for the pointer activation. Opening a file copy retains its own action. |
| PODxt live panels and Locker | PODxt Live diagnostics, Global settings, Show control values, Playing tone comparison, store confirmation headers and Locker bank headers | Records `PodxtAction::ToggleLiveDiagnostics`, `ToggleGlobalSettings`, `ToggleToneControlValues`, `ToggleRecallComparison`, `ToggleStoreConfirmation` and `ToggleLockerBank`. |
| Variax selector popups | Volume taper, model and electrical choices, library bank, preset placement and standard pickup position | Popup opens and selected choices use separate typed actions. See [Variax selector views](#presentation-controls). |
| PODxt selector popups | Stage parameter choices and Store destination bank and slot | Stage and Store popup opens and selected choices use separate typed actions. See [PODxt selector views](#presentation-controls). |
| PODxt Tone Locker drag sources | Start a file or device entry drag before release resolves the target | Typed file and device drag starts precede the existing `PodxtDropDirection` outcomes. See [explicit Locker copy and move commands](#presentation-controls). |
| HD500X | Default and parameter panels, indexed options, slider commits, dialogs and picker actions | The reviewed routes use typed HD500X actions. See the session log inventory for producer and fixture details. |

## Proposed follow-ups

Each proposed child is scoped to a 30–60 minute implementation slice. If the
required shared refactor exceeds the slice, keep its affected rows pending and
file the next focused child under the same heading.

### Offline files and libraries

[#344](https://github.com/guirossibrum/VariaxWorkbench/issues/344) covers the
first Variax file workflows. Use `variax --help` for the command list and
`variax edit --help` for edit options.

```sh
variax-workbench variax inspect library.vwb
variax-workbench variax extract library.vwb 1 0 model.vwm
variax-workbench variax replace library.vwb 1 0 model.vwm edited.vwb --confirm
variax-workbench variax edit edited.vwb --slot 1 0 --name Studio --output studio.vwb
variax-workbench variax edit studio.vwb --slot 1 0 --author Player --save --confirm
variax-workbench variax new collection studio.l6c
variax-workbench file copy studio.l6c archive.l6c
```

Bank and slot indices start at zero. Use `variax inspect FILE --slot BANK SLOT`
to inspect a model and its parameter IDs. Commands use the output path supplied
on the command line. Copies use atomic publication that refuses an existing
destination. In-place `--save --confirm` uses the editor's protected path and
external-change checks. Use `--cancel` in place of the output and confirmation
arguments to exit without opening the inputs. Existing scripts that use
`replace-preset` must also supply `--confirm`.

[#352](https://github.com/guirossibrum/VariaxWorkbench/issues/352) adds these
offline Variax tuning, pickup and library commands.

```sh
variax-workbench variax models
variax-workbench variax tunings
variax-workbench variax edit model.vwm --tuning-preset 'Drop D' --flatten --output tuned.vwm
variax-workbench variax edit model.vwm --pickup-position 2 neck --output neck.vwm
variax-workbench variax save-tuning tuned.vwm ./tuning-presets 'Stage tuning'
variax-workbench variax tunings ./tuning-presets
variax-workbench variax edit model.vwm --load-tuning ./tuning-presets 'Stage tuning' --output stage.vwm
variax-workbench variax delete-tuning ./tuning-presets 'Stage tuning' --confirm
variax-workbench variax inspect-backup BACKUP_DIR
variax-workbench variax import-backup BACKUP_DIR imported.vwb
variax-workbench variax convert-backup LEGACY_BACKUP_DIR converted.vwb
variax-workbench variax export-html imported.vwb models.html
```

Tuning strings are numbered from 0 (low E) to 5 (high E). Tuning presets,
explicit shifts, reset and semitone transposition preserve the enable setting.
Use `--tuning on` or `--tuning off` to change it. Twelve-string mix uses fractions from
0 to 1, and detune uses cents. On a twelve-string body, `--mix-all` sets the
six mixes together, and `--reset-detune` zeros all six detunes. Standard pickup
positions use the selected body. Pass `--body-definitions DIRECTORY` to use
the same optional body-definition files as the GUI. Use `--model` with an ID
from `variax models` to select a body or pickup. Use `--keep-controls` to keep
electrical values when selecting a pickup. Use
`--apply-pickup-control-defaults` to apply Auto-select's current-model values
without changing either pickup type. `device follow variax` reports physical
tone, clip, and DSP overload as stream events. DSP overload is printed once
per event, so the stream can continue without a dialog acknowledgment.

The tuning library directory uses the desktop's numbered JSON snapshots.
Point the commands at the desktop's `tuning-presets` folder to share it.
`save-tuning` requires `--slot BANK SLOT` for a bank or collection. Replacing
or deleting a saved tuning requires `--confirm`. Each accepted change
publishes a new snapshot and preserves the earlier revisions.

`inspect-backup` and `import-backup` use the complete backup admission check,
including all twelve bank names. `convert-backup` accepts older verified
60-slot settings backups and uses Workbench defaults for missing bank names.
The output must be outside the source backup folder. Exported banks contain
editor settings for the stored slots. Tone positions may reflect the live
knob. `export-html` works with a model, bank or collection. Import,
conversion and export publish to a new path. Use `--cancel` in the destination
or action position shown by the command help to exit before opening inputs.

Use the [offline editor session](#offline-editor-sessions) for document
history, clipboard and swap, and dirty-document choices. Variax session edits
accept the same tuning and pickup edit options, one per command.
The [shell and diagnostics commands](#shell-and-diagnostics) cover inspector
views and persistent editor preferences. The owner exempted the desktop
pickup foreground gesture in #366. Use `open-downloaded variax` to reopen a
[download retained by a device session](#device-reads). An explicitly saved
`.vwb` can be opened by path with `variax inspect`.

PODxt [#345](https://github.com/guirossibrum/VariaxWorkbench/issues/345) and
HD500X [#346](https://github.com/guirossibrum/VariaxWorkbench/issues/346)
track their respective family file workflows.

#### Workbench HD offline editing and librarian (#525, #528)

`workbench-hd edit FILE` uses the same offline drafts as the desktop tab.
The first preset is active on open. Use `--slot BANK SLOT` to select a
zero-based position, `--select-all` to select populated rows while keeping the
active position, and `--copy` to snapshot the selection in list order.
`--paste` replaces consecutive drafts starting at the active position when
the full selection fits. Each changed slot adds its own undo step. Copy
includes the preset name, parameter values and opaque WB2 data.

Use `--set GROUP INDEX uint|float VALUE`, `--undo`, `--redo`, or
`--revert-to-original` on the active preset. The CLI prints its parameter
records by default. Finish with `--list` to inspect the 60 list positions
and their status, or `--save-as OUTPUT` to publish a new copy of the file
with its current drafts. All these actions run offline.

#### Remaining offline editor actions (#369)

These commands run inside `variax-workbench session`.

```text
podxt playing-copy PODXT_BACKUP
podxt playing
podxt channel-view PODXT_BACKUP 1:1
podxt channel-open PODXT_BACKUP 1:2 --save-as first-draft.l6t
podxt export-device-list PODXT_BACKUP inventory.html
podxt locker-save-copy PODXT_BACKUP 2:1 setup.l6a
podxt locker .
podxt locker-copy-file 1 duplicate.l6t
podxt locker-preview-drop file PODXT_BACKUP amp.l6t 1:1 staged-file.bin
podxt locker-preview-drop device PODXT_BACKUP 1:2 1:1 staged-slot.bin
podxt locker-cancel-drop file
```

The capture commands require a
complete verified 299-entry backup. `playing-copy` also requires the
`current-before.syx` capture in the backup manifest. `playing` inspects that retained snapshot without
changing the draft. Channel copies edit the captured stored tone and use the
same dirty-document choices as `podxt open`. Use `--save --confirm` to keep
the filename of an eligible opened tone or `--save-as FILE` for a new copy.
Use `podxt save-tone --rename`, `--keep-name --confirm`, or `--cancel` for
the filename prompt. Compatible PODxt sources open as drafts for Save As.
Both file editors support `copy-settings`, `paste-settings --confirm`,
`copy-settings-to-swap`, `paste-settings-from-swap --confirm`, and
`swap-settings --confirm` for the current patch.
Device-list export covers tones and both setup banks.

The Tone Locker can copy a listed file to a new destination. Use the existing
`podxt move POSITION` to reorder entries within an editable collection
folder or fixed bank. The desktop blocks dropping a file onto its own file
list. Releasing a device or file drag outside a target cancels it, and
`locker-cancel-drop device|file` records that outcome. The two
`locker-preview-drop` forms take a file path or a backup slot as the source,
and a backup slot as the target. They run the desktop's Tone Locker payload
comparison against that captured slot and save the candidate only when it
differs. The preview output is the initialized 160-byte tone payload for offline
inspection. Device store and Sync are separate workflows.

Use `podxt edit --set VOL_PEDAL_LEVEL VALUE` to change the file's stored
percentage. PODxt wire encoding still writes the canonical value 127 for
that field. The `mod-p5` and `delay-p5` rows stay pending on #369. The PODxt
Live model table contains no applicable definition for either control, so
the editor refuses both keys and the existing opaque bytes are preserved.

```text
open variax library.vwb
variax open model.vwm
variax save-name --rename
variax return-library --save-as changed-model.vwm
variax new-model existing.vwm
variax new-model new-name.vwm --retry
variax open-backup GUITAR_BACKUP imported.vwb --keep
variax open-backup GUITAR_BACKUP replacement.vwb --replace --confirm
variax render coefficients.bin
```

Opening a standalone Variax model parks the library and its selected slot.
Return can save a new copy, discard with confirmation, or cancel when the model has
unsaved edits. If a new-model filename collides, use `--replace` to
replace it or `--retry` with a new path.
Importing from a verified local backup publishes a fresh library in both
decision paths. `--keep` retains the draft and `--replace --confirm` opens
the new library after successful publication. `render` uses the selected
Variax 300/600 model and the editor's bundled model definitions to generate a
program image offline.

The owner approved these four desktop exemptions on 2026-11-29.
[Owner decision covering #366 and #369](https://github.com/guirossibrum/VariaxWorkbench/issues/366#issuecomment-7258730478)

- **Open model, library, or slot menu.** Opening these menus displays choices
  without changing the selected document or model. Invoke the corresponding
  action directly.
- **Done in Tuning Presets and OK in Sync's “Nothing to do” dialog.** These
  dismissals leave the model and device unchanged. The CLI prints the results
  and returns directly.

#### HD500X offline files (#346)

Use `variax-workbench hd500x --help` to see the registered commands. `inspect`
opens H5EP presets, H5ES setlists, and H5EB bundles using the editor's bounded
file parser. `extract INPUT OUTPUT SETLIST PRESET` exports an independent
child from a setlist or bundle. Use zero-based indices and setlist 0 for H5ES.
`save-copy INPUT OUTPUT` preserves the original file bytes, including opaque
data. File association leaves physical target applicability unknown.

Use `controls FILE SLOT` to find the supported selectors on a zero-based FX
slot. `edit INPUT OUTPUT SLOT …` accepts the shared editor's effect enable,
type-1, mapped and numeric controls. Octave Fuzz model replacements use
`defaults GROUP MODEL --confirm-reset`, with options from the GUI's fixed,
distortion, dynamics, and reverb defaults.

`choice INPUT SLOT TYPE MODEL KEY INDEX` validates one choice against the
current file and previews it without writing. Pass `--apply OUTPUT` to save
the changed copy or `--discard --confirm-discard` to discard the choice.
Each invocation opens the input and validates it afresh. Every output path
must be new. Pass `--cancel` alone after any subcommand to cancel before
opening the input.

Use an [HD500X offline session](#hd500x-offline-session-adoption) to keep
a library, working drafts and staged choices open across commands.

#### Librarian parity (#402)

`podxt library --help` lists offline collection commands. `library new` creates an empty folder. Use `browse` or `preview` to inspect a library, `extract` to choose a destination for one tone and `save-selected` to generate separate filenames for a selection. File-stage **Export file tone list** and `podxt export INPUT OUTPUT` use Location, Name and Notes. A standalone tone is one numbered row. Fixed bundles and collections keep their ordered headings and location labels. The GUI exports the active in-memory draft.

```text
podxt library browse set.l6c
podxt library add-folder set.l6c new-set.l6c Encore
podxt library unlock live.l6b unlocked.l6c --confirm
podxt save-selected set.l6c FILES 1:1 2:3
podxt library export set.l6c set.html
```

For a PODxt Pro tone, use `podxt edit INPUT OUTPUT --choice FXLOOP_ENABLE 1`
to enable the FX loop or use value `0` to bypass it. In `session`, use
`podxt edit --choice FXLOOP_ENABLE 1` on the selected Pro tone. Both flows
use the same file control as the editor. Desktop PODxt and PODxt Live
refuse the choice.

Inside `session`, the PODxt `device-locker` commands `send-file`, `send-browser` and `stage-bundle --confirm` update the local library image. `get-browser`, `save-selected`, `save-bundle` and `export-html` read that image. `queue slots SLOT... --confirm` uses the same one-block Sync command and backup admission as the desktop.

`device-locker copy SLOT...` and `stage-clipboard SLOT...` use the first named slot, matching the device tree's first selected patch. Paste marks that slot unsynchronized even when its bytes match; both commands only change local state ([#573](https://github.com/guirossibrum/VariaxWorkbench/issues/573)).

In a PODxt session, use `podxt library-browser open FILE`, `list`, `detach ID` and `close ID` to manage separate browser views. The first browser opens attached. Additional browsers open detached. Opening the same source again selects its existing view. Use `podxt library swap-folders`, `move-folders`, `insert-tones`, `drop-tones` and `drop-banks` to write grouped edits to a new file.

The `podxt device-locker` group commands are `drop-device-group` for swaps, `drop-device-reorder` for insertion at an edge, `drop-device-copy`, `drop-browser-tones`, `drop-browser-banks` and `get-browser-tones`. Device-tree swap, insertion and copy preserve the supplied source order; identical drops still mark affected slots unsynchronized. These staging commands send no device messages ([#573](https://github.com/guirossibrum/VariaxWorkbench/issues/573)). `drop-device-bank SOURCE DESTINATION` applies the fixed device-bank swap validation; a self-drop is a no-op and incompatible bank types are rejected. `get-bank` saves a bank as a collection. Audition with `audition-file` or `audition-browser`. `replace-bundle` stages the whole image and auditions the explicitly named playing channel. These auditions require `--yes --confirm` and use the enabled edit-buffer send path. Use `apply-setup-file` or `apply-setup-browser` for a working-tone setup transfer through the separately enabled targeted send path.

Variax session selectors use zero-based positions. A Get or Send without a slot copies the bank's model entries. `variax library select-folder BANK` also supports empty folders. `variax library convert FILE --confirm` writes an unlocked copy of the active fixed bundle. Use `variax extract BANK SLOT FILE` for a single manually named model.

The Variax Follow draft baseline reports the startup bank-match result and match count, with zero-based bank and slot when identified. Missing, duplicated and ambiguous matches remain unselected; the session log records the match classification and count without bank or preset names ([#571](https://github.com/guirossibrum/VariaxWorkbench/issues/571)).

In Session, open two libraries with separate `open variax FILE` commands.
Use `tab ID` to work on either library and `close` to resolve that
library's draft. These commands cover the attached and detached browser
workflow in the terminal. `save --confirm` saves to an opened source,
and `save-as FILE` makes a new file. `variax library unlock --confirm`
converts the current draft before Save As. Row arguments use `BANK` for
a bank or folder, and `BANK:SLOT` for a model. The shared audition path
requires `--yes --confirm`. Hardware verification is pending.

```text
variax get-from 1 2 --confirm
variax send-to 3 --confirm
variax save-selected FILES 0:0 3:2
variax library add-folder Encore
variax library move folder 0
variax library delete model --confirm
variax library preview 2 3
variax library rename 2:3 "New Name"
variax library delete-rows 2:0 2:1 --confirm
variax library drop move on 2:0 0:1 0:3 --confirm
variax library drop --from BAND.l6c copy after 2 0 1 --confirm
variax library files home
variax library mkdir Encore
variax library rename-file previous.vwm next.vwm
variax library delete-file next.vwm --confirm
```

#### PODxt Live files and libraries (#345)

```sh
variax-workbench podxt --help
variax-workbench podxt library new Empty.l6c  # empty collection, one New Folder
variax-workbench podxt new-collection Set.l6c  # starter collection, one tone
variax-workbench podxt controls Set.l6c 1:1
variax-workbench podxt edit Set.l6c Set-draft.l6c --entry 1:1 --name "Opening tone" --set TEMPO 132
variax-workbench podxt duplicate Set-draft.l6c Set-two.l6c 1:1
variax-workbench podxt remove Set-two.l6c Set-final.l6c 1:2 --confirm
variax-workbench podxt export Set-final.l6c Set-list.html
```

`inspect` and `library browse` also show mixed PODxt Live and PODxt/PODxt Pro collection entries read-only, with each target and form.
`inspect` identifies the file by content and lists bank entries. `controls`
lists the selected tone's available edit keys, displayed units, and choice IDs.
Use `--block BLOCK` to inspect one group.
Offline amp model selection preserves the stored controls. The
`--load-amp-defaults` and `--keep-amp-settings` flags are accepted for
compatibility and have no effect on file edits. Connected direct editing
uses its separate [amp-defaults setting](#podxt-session-modes-tone-recovery-and-device-check).
`edit` applies its requested changes in order and writes one copy after all
edits validate. Model pack eligibility uses the explicit `--packs` mask.
`move` reorders entries within a bank or folder and `extract` saves one entry.
The librarian `library move` command uses the same checked same-bank reorder. `library delete` refuses a locked-only selection before saving.
`files` lists Tone Locker filename candidates. `backup-list` and
`backup-extract` validate a complete saved PODxt library before listing slots
or producing a tone or setup copy. All indices are one-based.

The PODxt editor's Save Copy policy applies to CLI writes. Use `--cancel` as
the output argument to cancel before input is opened. Removal and EQ reset
require `--confirm`.

[PODxt offline sessions](#podxt-offline-session-adoption) provide
stateful file history, settings swaps and draft decisions.
The imported backup commands take a directory per invocation. Persistence
of the selected startup library remains on
[#345](https://github.com/guirossibrum/VariaxWorkbench/issues/345).

`podxt library-browser save ID --confirm` saves a named browser, and its
`close ID` accepts `--save --confirm`, `--discard --confirm`, or `--cancel`.
Use `podxt library-browser save-copy ID FILE` with a new path for Save As.

`podxt collection-list FILE` and `podxt collection-open FILE BANK:TONE` browse
and open a Bass PODxt Live collection member. `podxt collection-warning
show|hide` controls the separate collection-preservation warning.

In PODxt sessions, opening a Bass PODxt Live tone prints the translation
warning and creates an untitled PODxt Live draft. `podxt translation-warning
show|hide` controls the optional warning; clearing optional dialogs restores it.
Older file repairs remain pending on [#606](https://github.com/guirossibrum/VariaxWorkbench/issues/606).

Individual PODxt, PODxt Pro and PODxt Live files keep the stored target,
version and unknown chunks with `podxt copy` or a normal editor save.
`podxt inspect FILE` displays the stored product. Use
`podxt convert-to-live INPUT OUTPUT` to change the target word in a new copy.
The Line 6 Edit 3.06 reference is `L6ToneFileIFFMap.CreateContainer` for the
shared IFF containers and `L6ToneCompatibilityFilter.IsDataCompatible` for the
product grouping. `L6SharcToneMIDITranscoder.DecodePatch` supplies the selected
product identity to patches decoded from device data. See
[the model coverage evidence](research/line6-edit-model-coverage.md) and
[record 483](../research/line6-edit-models.json).

### Offline editor sessions

Run `variax-workbench session` to read commands from stdin, or
`variax-workbench session FILE` to run a UTF-8 script. Get the full list from
`variax-workbench session --help` or `help` within a session.
[#351](https://github.com/guirossibrum/VariaxWorkbench/issues/351) adds
the shared session and its first family, Variax.
[#356](https://github.com/guirossibrum/VariaxWorkbench/issues/356) adds PODxt Live.

```text
# Example session script
open variax "my library.l6c"
variax edit --slot 1 0 --name Studio
variax copy model
variax select 2 1
variax paste model --confirm
undo
redo
close --save-as "studio library.l6c"
quit
```

Each line is one command. Quote spaces and use single quotes around Windows
paths. The CLI does no shell expansion. Relative paths are resolved against
the process working directory. `open` and `new` select the new tab. Use `tab`
to list tab IDs and dirty markers and `tab ID` to select a tab. Variax
selection, history and the model, bank, model-swap and bank-swap buffers
belong to each document. Use one `variax edit` option per line.

The Variax Edit menu uses the same `undo`, `redo` and
`revert-to-original` session commands. Revert is one undoable action.
For a file, the original is the snapshot captured when the tab opened it.
A verified guitar read, Write or Sync updates the original from the reported
rows and starts a new history. Use `undo --live --yes --confirm`,
`redo --live --yes --confirm` or `revert-to-original --live --yes --confirm`
to restore the Variax working buffer before changing the tab. The existing
live send path supports `--unit ID`. Use `--live --cancel` to cancel.
The shell and family history actions log the operation and outcome.

Session tokenization uses `shlex::split`, pinned to `=2.0.1` and recorded
in three Cargo lockfiles. It handles quoting, escapes, comments and malformed
input consistently on Linux, macOS and Windows. The tokenizer is pure Rust
with no dependencies or native build tools. Workbench passes its tokens
directly to the command parser. The upstream changelog records tokenizer
fixes and maintenance releases, including the 2.0.1 documentation build
fix. Review the changelog and run the session fixtures before changing the
pin. If upstream maintenance stops, replace the single call with a local
tokenizer and preserve the command grammar with cases for quoted paths,
empty arguments, escapes, comments and malformed input.

`close` targets the active tab. `quit` checks every open tab. Both report
which changes would be lost, and leave the tabs available for further
commands. Use `--cancel` to keep editing, `--discard --confirm` to discard,
or `--save --confirm` to save pending Variax edits to their source files.
For Quit, those saves run in tab order and a failure keeps every tab open,
including earlier tabs whose saves succeeded. `close --save-as FILE` saves
the active tab to a new path before closing. `quit --save-as FILE` saves a
sole dirty tab to a new path and closes the session. With multiple dirty
tabs, select each tab and use `save-as FILE` before retrying Quit. Variax and
PODxt Save As adopt the new path. Add `--replace` after the output path
to replace an eligible destination for `save-as`, `close --save-as` or
`quit --save-as`. The same flag is available for Variax New and Extract,
Variax Edit with `--output`, HD500X `save-copy` and Workbench HD Edit with
`--save-as`. Replacement requires an eligible existing model or preset with a supported
extension or no extension. Banks, collections, setlists and libraries require
a fresh filename. Variax Save As appends the extension when
needed, and in-place Save shares the editor's protected-path and
external-change checks. HD500X uses the copy policy described below.

A rejected command reports its line and the session accepts later commands,
so a script can resolve a refusal. The invocation exits unsuccessfully if
any command failed. Explicit Quit ends the script once resolved. Clean EOF
needs no decision. Dirty EOF reports the pending items and exits
unsuccessfully. The session attempts to preserve each dirty document in an
ordinary recovery file under a new private system temporary directory and
prints the path or the recovery failure. Open those copies to recover the
file edits. A reopened copy starts a new history and clipboard. The session
log contains typed outcomes and no recovery paths
or file contents.

### PODxt offline session adoption

Run a PODxt Live session with one-based bank and tone positions.

```text
open podxt Set.l6c
podxt select 1:1
podxt edit --name 'Opening tone'
podxt edit --set TEMPO 132
podxt swap-settings
podxt duplicate
podxt edit --set TEMPO 140
podxt swap-settings --confirm
undo
redo
close --save-as 'Rehearsal Set.l6c'
quit
```

`podxt inspect` lists bank or collection entries. `podxt inspect selected`
shows the selected entry. `podxt block BLOCK` narrows `podxt controls` to a
control group. PODxt name and metadata edits apply to the desktop working tone as text changes. The
session commands `podxt edit --name NAME` and `podxt edit --metadata FIELD VALUE` apply the submitted
value to the same working tone. Use one edit option per line. Undo and redo work on the
selected tone. Entry membership or order changes clear tone histories,
as in the desktop editor. The first `podxt swap-settings` captures model
settings. Later exchanges require `--confirm` and preserve tone names and
metadata. Capture and selection leave the saved-file baseline alone.

Use `revert-to-original` to restore the opened tone or bundle in one undoable step.
A Tone Locker library browser has its own collection history. In an editor
session, use `podxt library-browser history ID undo`, `redo` or
`revert-to-original` with the same prefix. Use
`podxt library-browser save-copy ID FILE` to save the result to a new path.

Use `save-as FILE [--replace]` to keep
editing or save a copy as part of Close or Quit. `podxt revert --confirm`
restores the current saved baseline. `open podxt FILE` opens a separate tab.
`podxt open FILE` replaces the active document and checks the same pending-file
evidence as Close. With edits pending, supply `--save-as FILE`,
`--discard --confirm`, or `--cancel`. The replacement must parse before
any pending work is saved or discarded. `podxt locker DIRECTORY` lists
offline file candidates. `podxt locker-open INDEX` follows the same open
decisions, and `podxt locker-close` closes the list.

Terminal edit commands apply validated text on submission. The desktop's
pre-Apply text draft action remains tracked on [#316](https://github.com/guirossibrum/VariaxWorkbench/issues/316).
Live Tone Locker and working-buffer drafts are tracked under [Live edits](#live-edits).

### HD500X offline session adoption

The CLI session from [#357](https://github.com/guirossibrum/VariaxWorkbench/issues/357)
uses the shared HD500X offline library and pending-change rules. The desktop
HD500X tab is deferred under [#477](https://github.com/guirossibrum/VariaxWorkbench/issues/477).
`open hd500x FILE` accepts H5EP, H5ES and H5EB.
`hd500x extract SETLIST PRESET` adds a standalone child entry and selects it. Use
`hd500x entry INDEX` and `hd500x slot SLOT` to select an entry and effect
slot. All HD500X indices are zero-based. `hd500x inspect` lists entries,
dirty markers, staged choices, and the active menu and reverb defaults panel.

This script uses a preset with model `0x020a001e` in slot 4.

```text
open hd500x example.5xe
hd500x slot 4
hd500x controls
hd500x choice stage 11 0x020a001e 0x3f100002 1
hd500x choice stage 12 0x020a001e 0x3f100004 1
hd500x choice apply 11 0x020a001e 0x3f100002
hd500x choice discard 12 0x020a001e 0x3f100004 --confirm
close --save-as example-edited.5xe
quit
```

`hd500x edit` takes the same edit forms as the one-shot command, acting on
the selected slot. Staged choices can coexist and are resolved individually.
Selecting a different slot or reselecting a library entry clears its staged
choices, as in the desktop editor. Switching tabs preserves each tab's state.
Use `hd500x menu` and `hd500x panel reverb-defaults on|off` to control the
active menu and reverb defaults panel. The HD500X editor has no Undo or Redo,
so those session commands report that there is nothing to undo or redo.

An HD500X save always creates a new file. `save-as FILE` writes the selected
entry's current bytes and updates that entry's saved baseline. `close --save-as
FILE` saves the pending entry before closing, even when another entry is
selected. `quit --save-as FILE` does the same when this is the only dirty tab.
Resolve staged choices first. If several entries are dirty, select
and save each with `save-as FILE`, then retry Close or Quit. Use `--cancel`
to keep editing or `--discard --confirm` to discard unsaved work. On dirty
EOF, the recovery directory contains a copy for each pending entry and a
`.session` script for each entry with staged choices. From that directory,
feed the script to the session to reopen the copy and stage the choices again.
Add further commands to apply or discard the stages and save the result.

### Presentation controls

[#377](https://github.com/guirossibrum/VariaxWorkbench/issues/377) covers
the panel, menu, selector and drag-start rows in the [#374 audit](#audit-of-controls-outside-the-typed-vocabulary).

| Desktop view or gesture | CLI equivalent |
| --- | --- |
| USB details | `device list` shows observed units and their route details. The macOS USB build includes the shared USB sidebar text for each observed PODxt Live. Firmware stays unverified in passive listings. |
| Variax Follow error | `device follow variax --yes` displays errors directly in the terminal, or as error events with `--json`. Follow retains its existing device consent and admission. |
| Variax model selector | `variax models` lists the shared body and pickup catalogue with model IDs. |
| Variax taper and electrical selectors | `variax choices electrical` lists values and GUI labels for taper, resistance and capacitance. Use the values with `variax edit --set`. |
| Variax library bank and placement selectors | `variax choices banks FILE` shows the editor's bank titles and availability. `variax choices placement FILE` lists the existing target slots with their bank and preset names. Indices are zero-based. |
| Variax standard pickup position selector | `variax choices pickup-positions FILE [--slot BANK SLOT] [--body-definitions DIR]` lists the positions for the selected body. As in the editor, a middle position appears only for bodies that define one. |
| PODxt file Tones and Tone metadata | `podxt inspect FILE` lists the bank or collection. Add `BANK:TONE` to view a selected tone and its metadata. |
| PODxt A.I.R., More tone settings and Stage parameter selectors | `podxt controls FILE [BANK:TONE] [--packs MASK] [--block BLOCK]` lists the shared table rows, including `ROOM_LEVEL` where the selected tone exposes it. Edit flags for loading amp defaults and selecting packs are listed by `podxt edit --help`. |
| PODxt channel actions menu | `podxt channel-actions BACKUP_DIR BANK:TONE` previews the captured channel and its file-copy action. Use `podxt channel-open` in `session` to open a copy. |
| PODxt Live diagnostics and Show control values | `podxt live-diagnostics` lists the read options. Supply `BACKUP_DIR` to inspect the verified playing-tone capture, and add `--controls` for the diagnostic control values. |
| PODxt Global settings | `podxt global-settings` lists the global IDs. Add captured replies as decimal `ID=RAW` values or `ID=-` for no reply. The view uses the editor's signed display. |
| PODxt Playing tone comparison | `podxt recall-comparison BACKUP_DIR BANK:TONE` compares the verified playing-tone capture and a saved tone channel with the editor's recall comparison. |
| PODxt Live diagnostics Store confirmation and destination selectors | `podxt store-destinations [BANK]` lists banks or slots. `podxt store-preview BACKUP_DIR BANK:TONE` shows the verified original, candidate and confirmation phrase. Add `--playing` to preview the captured playing tone at a tone-channel destination. For staged Sync slots, use `podxt device-locker prepare SLOT|batch` in `session`. These previews only read local data. Current-tone and saved-slot Store actions are in PODxt Live diagnostics. |
| PODxt Tone Locker bank headers | `podxt backup-list BACKUP_DIR --bank BANK` lists a captured bank. Use `tones`, `amp-setups` or `fx-setups`, or a one-based bank number. |
| PODxt Tone Locker file and device drag starts | In `session`, use `podxt locker-copy-file` for a listed file and `podxt locker-save-copy` for a captured device slot. Use `podxt move` for a move within an editable file bank or folder, or `podxt locker-preview-drop file\|device` to compare the candidate at the captured destination. |

The captured PODxt views use local backups. Showing the captured playing
tone requires a manifest-listed `current-before.syx`. Popup activations
and Locker drag starts log typed action and input facts. The logs omit the
choice text, unsubmitted input and drag payloads.

### Shell and diagnostics

Run `variax-workbench version` for the version and build shown in desktop Help.
The diagnostics commands work in core-only builds.

```sh
variax-workbench diagnostics status
variax-workbench diagnostics log-folder
variax-workbench diagnostics logs --data-dir /path/to/workbench-data
variax-workbench diagnostics status --log SESSION.jsonl
variax-workbench diagnostics export-log --log SESSION.jsonl --output NEW-COPY.jsonl
variax-workbench diagnostics export-log --cancel
```

`log-folder` prints the path to `Documents/Variax Workbench/log/`. The default
`logs` command also lists Workbench sessions in the old app-data folder.
Use `--data-dir` to select only that folder's `logs/` subfolder. Add `--open`
to use the same file-manager
action as the GUI. `status` reports that logging is inactive for the standalone
CLI and shows its compiled default level. With `--log`, it reports whether the
session is in use, records a shutdown, or has a size-limit record. Open any
part to inspect the whole session. Archived logs may omit a shutdown record
when the minimum level excluded it.

Choose the source explicitly. For a log in use by an open desktop session,
use the desktop Diagnostics export so the writer can take the snapshot.
CLI export combines all parts of the selected session in order. It publishes
the JSONL copy atomically and refuses existing destinations.
Canceling leaves the filesystem untouched.

[Offline editor sessions](#offline-editor-sessions) cover tab close and Quit
decisions.

[#366](https://github.com/guirossibrum/VariaxWorkbench/issues/366) adds these
offline views and actions.

```sh
variax-workbench variax preferences --json
variax-workbench variax preferences --author 'Ana'
variax-workbench variax folder artwork --open
variax-workbench variax folder body-definitions --set DIRECTORY
variax-workbench variax panel pickups MODEL.vwm --json
variax-workbench variax panel controls LIBRARY.vwb --slot 1 0
variax-workbench variax factory-archive --set ARCHIVE.vxf
variax-workbench variax factory-reference 1 --json
variax-workbench podxt model-packs
variax-workbench diagnostics help-links
variax-workbench diagnostics repository CHECKOUT --json
variax-workbench diagnostics device-check-report SAVED.txt --output NEW-COPY.txt
variax-workbench device firmware variax ARCHIVE.vxf
variax-workbench hd500x device-descriptor DESCRIPTOR.bin
variax-workbench gui --preset MODEL.vwm --tab pickups --screenshot NEW.png
```

- Preferences, folder choices and the factory archive use the desktop's
  settings and validation. Pass `--data-dir DIR` before the action to use a
  different Workbench data directory. `--cancel` exits without changing it.
  Pass an empty author to clear the default. Folder commands print the
  resolved artwork or body-definition path. Body definitions are bundled
  when no override is configured. `--open` uses the desktop file-manager
  opener. Model packs is a menu of flags in the PODxt editor. The CLI prints
  that menu's masks for use with `podxt edit --packs`.
- `panel body|pickups|controls` uses the editor's catalogue, slots and
  availability rules. It reports stored values and preserves their raw bits.
  A bank selection uses zero-based indices. The factory view covers banks
  1–10 from bridge to neck. It uses the remembered verified 3.10 archive or
  an explicit `--archive FILE`.
- Repository details are read from local Git, and Help links print their
  destinations. Supply a saved sanitized Device Check report to print its
  exact text or save a new copy. Reports and screenshots refuse an existing
  destination. The screenshot uses the desktop GUI build with a display and
  skips its startup connection flow.
- Firmware inspection accepts local Variax 600 and PODxt Live archives and
  checks their declared product and version. The HD500X selector inspects
  FORM/L6FF structure with physical applicability unknown. The HD500X
  descriptor command accepts a single complete offline Windows driver device
  descriptor. Workbench HD and JTV-69 firmware inspection remain catalogue-only.
- To open an offline editor from the terminal, choose `session` and use
  `new` or `open` with the relevant family.

#### Approved desktop exemptions (#366)

The owner approved these nine desktop rows on 2026-11-29.
[Owner decision](https://github.com/guirossibrum/VariaxWorkbench/issues/366#issuecomment-7258730478)

| Exempt row | Reason |
| --- | --- |
| `ShellAction::Home`, `ShellAction::EditOffline` | These select the desktop Home view and clear tab focus. CLI operations select the desired workflow directly, and offline session tabs and drafts remain accessible. |
| `ShellAction::OfflineMenu`, `ShellAction::ToolsMenu` | These expand desktop menus. CLI help lists the direct commands for the choices. |
| `Control::ShellCommand`, `UiAction::ShellCommand` | These carry a concrete shell action and its input gesture in the log. The typed shell actions have their own coverage rows. |
| `UiAction::Button` | This generic log event records button activation. The action it carries is tracked through the control and workflow rows. |
| `EditorAction::FrontPickup` | This changes which pickup sprite is painted on top for desktop interaction. The preset's pickup settings are independent of the foreground sprite. |
| `VariaxCommand::CopyFollowError` | This copies transient text from a running desktop Follow panel to the GUI clipboard. The panel's free-form error is absent from saved diagnostics. CLI Follow surfaces its own failure text under #363, which can be captured directly. |

### Variax Bass reads

The Device connections screen, Home and the CLI share the active-buffer,
single-slot and 48-slot capture actions. Each CLI action takes a fresh JSON output path and
`--yes`. The single-slot action also takes a hexadecimal index from `40`
through `6F`. Use `--unit ID` to resolve several attachments.

| Device connections and Home action | CLI command |
| --- | --- |
| Read active buffer | `device bass-read-current NEW_FILE --yes` |
| Read one slot | `device bass-read-slot HEX_SLOT NEW_FILE --yes` |
| Read all slots | `device bass-read-all NEW_FILE --yes` |

The [test procedure](research/variax-bass.md#workbench-read-only-testing)
describes the capture and the [switch inventory](switch-state.md) lists
availability. [#694](https://github.com/guirossibrum/VariaxWorkbench/issues/694)

### Variax Bass writes

A build with an open [write switch](switch-state.md) adds two menus beside the
reads for a Variax Bass 705 with firmware 2.01. The shipped switches are
closed. Each action takes a JSON capture saved by a Bass read. The app asks
before a store; the CLI needs `--yes` and `--confirm`.

| Device connections and Home action | CLI command |
| --- | --- |
| Store in a slot | `device bass-store HEX_SLOT CAPTURE_FILE --yes --confirm` |
| Send to active sound, Pickup filters | `device bass-live-edit filters CAPTURE_FILE --yes --confirm` |
| Send to active sound, String levels | `device bass-live-edit levels CAPTURE_FILE --yes --confirm` |
| Send to active sound, Block enables | `device bass-live-edit enables CAPTURE_FILE --yes --confirm` |

The CLI option `--from HEX_SLOT` takes one sound from a capture with several.
The [protocol notes](research/variax-bass.md#workbench-writes) describe the
checks. The paths are untested on hardware.
[#723](https://github.com/guirossibrum/VariaxWorkbench/issues/723)

### Device reads

PODxt Live Device CLI commands use WinUSB interface 0 on Windows for
identity, reads, downloads, backup, diagnostics, Follow, Tuner, tone audition,
edits, stores and the retained editor session. They use the shared procedures,
consent and session logging. Access is gated by the closed
[WinUSB route switch](switch-state.md). Windows hardware verification is
pending ([#666](https://github.com/guirossibrum/VariaxWorkbench/issues/666)).

The Linux Spider V30 owner diagnostic runs in this order. Passive listening
observes unsolicited MIDI for one second. Identity sends one inquiry and
records the complete recognized reply frames with host-observed timings.
After normal identity, the current-preset step sends the librarian hello,
handshake and working-buffer read in order. It waits for each reply before
sending the next request. The report records both four-byte reply words
and the read status, body length and body. Press Enter to run a step,
`s` to skip it or Ctrl+C to stop and save what was collected. Use a fresh
report filename:

```sh
variax-workbench device spider-v30-diagnostic --yes --save-report spider-v30-report.txt
```

The [switch page](switch-state.md) lists the diagnostic paths. The report
omits host and device paths and describes unrelated MIDI by length. Review
the identity and preset payloads for private data before sharing the report.
The Drive edit is skipped pending a verified mapping of its live indexes.
Authentic Remote preset and archive exports are a separate capture. [#700](https://github.com/guirossibrum/VariaxWorkbench/issues/700), [#542](https://github.com/guirossibrum/VariaxWorkbench/issues/542), [#544](https://github.com/guirossibrum/VariaxWorkbench/issues/544)

The contributor diagnostic `device connect-test variax --yes --save-report FILE`
uses the existing universal identity exchange on a standalone Variax USB
Interface or through PODxt Live. Choose a unit with `--unit ID` when several
routes match. The command prints a plain-text report and saves the same
measurements to a new JSONL file. Each received byte records host elapsed
time and time since the previous byte. Bytes from the same transport read
share a timestamp. After the transport read containing the complete reply, the command listens
for one second and reports the host-observed quiet interval. The report includes decoded
identity and firmware when available and leaves out device paths.
Only identity requests are sent. Upload behavior remains unmeasured.
[#692](https://github.com/guirossibrum/VariaxWorkbench/issues/692)

Device library backups default to `Documents/Rig Check/backup/`. Use
`--output BACKUP_ROOT` for a different parent folder.

Use the [CLI test card](test-cards/cli-owner-test-card.md) for the first
physical CLI run on the Linux and macOS owner builds.

[#349](https://github.com/guirossibrum/VariaxWorkbench/issues/349) covers
passive discovery, checked identity and Variax current settings.
The startup and Home inventory **Retry** action uses the existing Detect
devices mapping to `device list`.

```sh
variax-workbench device list --json
variax-workbench device status podxt --unit podxt:8-2.1 --json --yes
variax-workbench device status variax --json --yes
variax-workbench device read-current variax --json --yes
variax-workbench device read-current podxt --json --yes
variax-workbench device backup variax --output BACKUP_ROOT --json --yes
variax-workbench device backup podxt --output BACKUP_ROOT --json --yes
```

- `list` uses OS metadata. A PODxt Live row reports USB presence. Its Variax
  row reports a possible route through interface 1 until the guitar answers.
  Firmware and connected operations require checked identity and release.
- With a single bridge, `status --yes` checks the PODxt and then the linked
  guitar. A family selector scopes the result. When several units match,
  select the logical ID from `list`. The existing native routes can still
  decline verification on a rig with multiple PODxt Live attachments.
- `read-current variax` verifies the PODxt and Variax identities first, then
  reads the guitar's 192 bytes of current settings metadata. It publishes
  settings after both blocks arrive and the interface is returned. This is
  a working-buffer metadata snapshot, not a preset or library backup.
  The retired top-level `read-current` points here. Use
  `device download variax --edit-buffer --output FILE --yes` for a new
  `.vwm` file on the Linux or macOS PODxt Live USB route.
- Active commands default to No. `--yes` consents to the selected command's
  identity and read exchanges. Ctrl+C requests cancellation and lets the
  transport finish checked cleanup. A stopped command exits nonzero. In JSON
  mode, stdout contains the structured report and stderr contains the error
  summary. The session log records outcomes without settings or unit IDs.
- Passive discovery is available on Linux, with active Linux and macOS paths
  in USB builds. Hardware verification is pending.

[#355](https://github.com/guirossibrum/VariaxWorkbench/issues/355) adds the
PODxt Live current tone and the two Device Check library backups.

- `read-current podxt` verifies PODxt Live firmware 3.01 and reads the
  168-byte current tone. JSON includes the name, Device Check summary and
  128 raw control values in MIDI controller order.
- The backup output is a parent directory. Each capture creates a new dated
  folder with the Device Check files and SHA-256 manifest. An existing capture
  is preserved. A stopped sweep keeps the data it captured in an
  `-INCOMPLETE` folder and reports a partial result with a nonzero exit.
- `backup variax` is available on Linux and macOS USB builds. It switches
  through 60 presets, reads their metadata and 12 bank names, and attempts to
  reselect the original preset. A silent identity request receives one retry
  on that connection and one fresh connection after checked release if still
  quiet. The result includes the switch-back outcome. [#437](https://github.com/guirossibrum/VariaxWorkbench/issues/437)
- `backup podxt` reads 299 stored tones and setups by address. It also
  queries installed packs and reads the current tone before and after the
  sweep. Both backup commands require `--yes` and an explicit output folder.
  Ctrl+C stops the sweep at a read boundary and allows checked cleanup.

[#362](https://github.com/guirossibrum/VariaxWorkbench/issues/362) adds the
guided Device Check and the full-byte Variax library backup.

```sh
variax-workbench device check
variax-workbench device check --report --save-report device-check.txt
variax-workbench device backup variax --full --output BACKUP_ROOT --json --yes
variax-workbench device backup variax --skip
variax-workbench device status variax --yes --skip-startup-backup
variax-workbench device status podxt --yes --startup-backup BACKUP_ROOT
```

- Device Check prompts for the USB list, one bounded Variax identity request,
  then the Variax current settings and PODxt Live current tone. It offers each
  step only after the preceding one passes. Answer `y` or `yes` separately.
  Enter or end of input declines the current step. The first step is
  available on Linux. Steps 2 and 3 require a supported USB build.
- Prompts and stage results appear on stderr. `--report` prints the same
  sanitized steps 1–2 report as the GUI to stdout. `--save-report FILE`
  saves it without replacing an existing file. To repeat the USB binding
  check after step 2, save the report and start a fresh Device Check.
  Ctrl+C stops the ladder. An in-flight settings read finishes its checked
  release before the command returns.
- The Linux Device Check extension `backup variax --full` verifies the attached rig, then reads all
  60 stored programs and their metadata. It reads each of the 12 bank names
  twice and checks the exact name bytes before accepting it ([#461](https://github.com/guirossibrum/VariaxWorkbench/issues/461)). It changes presets and
  attempts to reselect the original. Verified program files contain 3,276
  bytes each, including the firmware checksum. A stopped sweep preserves
  completed files in an `-INCOMPLETE` folder and reports how many full
  programs it captured. Nothing is stored on the guitar.

[#368](https://github.com/guirossibrum/VariaxWorkbench/issues/368) adds
checked editor downloads on supported USB routes.

```sh
variax-workbench device download variax --yes --output guitar.vwb --json
variax-workbench device download variax --edit-buffer --yes --output current.vwm
variax-workbench device download variax --retry-guitar --yes
variax-workbench device download variax --recover-driver --yes
variax-workbench device download podxt --tone-bank --yes --output channels.l6c
variax-workbench device download podxt --library --yes --output library.l6b
variax-workbench device download podxt --startup-tone --yes --output current.l6t
variax-workbench device download podxt --startup-refresh --yes --output saved.l6b --edited-output playing.l6t
variax-workbench device download podxt --refresh --yes --output refreshed.l6b
```

- Supply `--yes` for the selected read and `--unit ID` from `device list`
  when there is more than one candidate. `--skip` exits before
  discovery. Ctrl+C requests a stop and checked cleanup. Text or JSON lines
  report the read count and outcome. A partial, stale or stopped read produces
  no editor document.
- See [Variax playback and backup](#variax-playback-and-backup) for the
  Workbench librarian commands, playing-state options and build availability.
- Variax library download reads 60 sets of preset settings and all 12 bank
  names. It selects presets during the sweep and requires verified return to
  the original preset. No edits or stores are sent. `--retry` repeats only
  silent or incomplete preflight attempts after checked release, with the
  desktop's 750 ms delay. Retry a failed sweep explicitly after checking the
  device state. `--retry-guitar` verifies the guitar connection.
  `--recover-driver` is explicit consent to recover an unbound Linux guitar
  interface before verification. Read-only Get Edit Buffer and library
  download also use the gated Windows VDI route.
- The shared device-tab Cancel control maps to `device download --skip` before
  starting, or Ctrl+C during an active download. The active read stops through
  the same family cleanup and checked-release path
  ([#568](https://github.com/guirossibrum/VariaxWorkbench/issues/568)).
- The PODxt editor reads the playing tone and its channel and packs with
  `--startup-tone`. The PODxt editor's initial refresh is `--startup-refresh`,
  and its manual refresh is `--refresh`. Both refresh modes read installed
  packs and all 299 stored tones and setups. The initial mode selects the
  playing channel from the post-refresh globals and reads the working buffer
  only when the edited flag is set. `--edited-output` saves that copy separately
  if the device provides it. The bundle keeps the stored slot.
  With a dirty PODxt file in a session, `--if-dirty save|discard|cancel` chooses
  what happens after the checked program read. `--dirty-save-as FILE` supplies
  a new non-overwriting path for Save. Without a choice, the command stops
  before the edited-state read. Cancel sends the open buffer first and leaves
  the file selected ([#568](https://github.com/guirossibrum/VariaxWorkbench/issues/568)).
  The default
  legacy PODxt download reads 128 saved channels
  as a collection. `--library` reads all 299 tones and setups in device order
  into a fixed bank. Reconnect the PODxt before retrying if a reply may still
  be pending.

In an editor session, omit `--output` to keep a completed capture in memory.

```text
device download variax --yes
open-downloaded variax
variax inspect
save-as 'guitar library.vwb'
quit
```

`open-downloaded FAMILY [CAPTURE]` opens the most recent capture for that
family or a numbered capture in a new tab. The session keeps earlier captures
and existing tabs through cancelled and failed reads. Use Save As to keep a
downloaded document. Standalone captures require a new output path and use
atomic, non-overwriting saves. Native verification is pending.
Use `open-downloaded-group FAMILY CAPTURE [FAMILY CAPTURE ...]` to adopt
explicitly listed, already completed captures in the supplied order. The
session reports each result and focuses the first tab opened. If every
capture fails, the command fails and leaves no active tab. Invalid command
syntax leaves the session unchanged. This covers completed-capture
adoption for **Open connected editors**. Discovery and starting downloads
for the selected group remain pending on its inventory row. Other
connection-window actions are tracked on
[#316](https://github.com/guirossibrum/VariaxWorkbench/issues/316).

#### Device diagnostics and string volume (#379)

```sh
variax-workbench device podxt-diagnostic globals --yes --json
variax-workbench device podxt-diagnostic packs --yes
variax-workbench device podxt-diagnostic tone --yes
variax-workbench device podxt-diagnostic --cancel
variax-workbench device check --simulation changed
variax-workbench device check --simulation unchanged
variax-workbench device string-volume preview 1 1 1 0.9 0.9 0.9 --yes --confirm
variax-workbench device string-volume store 1 1 1 0.9 0.9 0.9 --yes --confirm
variax-workbench device string-volume --cancel
variax-workbench device string-volume test preview BACKUP_DIR 1 1 1 0.9 0.9 0.9 --yes --confirm
variax-workbench device string-volume test store BACKUP_DIR 1 1 1 0.9 0.9 0.9 --yes --confirm
```

PODxt diagnostics use the editor's read procedures for a verified PODxt Live
3.01. Results appear after checked release. Global fields without a reply are
shown as unknown. In a supported USB build, Ctrl+C cancels an active read.
When a reply may still be pending, the CLI also reports the editor's reconnect
message. Use `--cancel` to cancel before opening a device.

Device Check simulation offers step 4 after the first settings read passes.
Answer yes to compare the synthetic string tuning with the first reading. The
guided live check offers steps 1–3. Its sanitized report still covers steps 1–2.

String Volume Setup uses the editor's USB routes on Linux and macOS. Windows
uses the standalone Variax USB Interface and PODxt VDI through WinUSB. See
[switch state](switch-state.md) for availability. Give slider fractions in
low-E to high-E order or pass
`--current` to use the initial slider positions. Enter, EOF or Ctrl+C
restores the starting levels when previewing. `store` sends one confirmed
request. The regular dialog command shares the Variax 500/700 admission
with the editor ([#681](https://github.com/guirossibrum/VariaxWorkbench/issues/681)).
The `test` modes retain their RAM evidence and read-back procedure.
[Test card](test-cards/string-volume-test-card.md)
The shared CLI dialog procedures have fake-transport coverage on Windows VDI,
including preview restoration and the single confirmed store. A fake Windows
VDI CLI run checks unit selection, consent, preview cancellation and checked
release. Windows VDI hardware is untested. [#672](https://github.com/guirossibrum/VariaxWorkbench/issues/672) ·
[Six-route fixture](../crates/line6-devices/src/family/variax/string_levels/tests.rs)

| Capability | Variax 600 | PODxt Live |
| --- | --- | --- |
| `ReadInstalledUsbComponent` | The bridged guitar has no separate USB firmware component. | The installed USB component remains unknown in [#20](https://github.com/guirossibrum/VariaxWorkbench/issues/20). |
| `OpenMidi` | `device status variax --yes` verifies the guitar over its bridged USB route. There is no standalone guitar MIDI port in the app. | `device status podxt --yes` opens the supported MIDI route and verifies live identity. |
| `BindDriver` | On Linux, `device check` steps 2 and 3 exercise the checked return of the existing guitar driver. | `device check` inspects the PODxt driver binding. Driver installation or binding is catalogue-only. |

The #274 Linux direct USB route is enabled for crate callers with a verified
attachment and rig lease. Linux PODxt CLI commands use ALSA. The separate #271
PODxt firmware-compatibility sweep stays outside Workbench.

### Follow and tuner

[#363](https://github.com/guirossibrum/VariaxWorkbench/issues/363) exposes the
editor's Variax Follow, PODxt Live Follow and PODxt tuner sessions in
supported Linux and macOS USB builds.

```sh
variax-workbench device follow variax --yes
variax-workbench device follow podxt --yes --json
variax-workbench device follow podxt --yes --draft FILE.l6t --draft-channel CHANNEL --confirm
variax-workbench device tuner podxt --yes --analog
```

Use `--unit ID` from `device list` when several units of the requested family
are observed. Follow reports physical notices and any PODxt tone refreshes from
the editor's checked reader. Variax Follow stops when the guitar disconnects.
The PODxt tuner samples note and signed cents until Ctrl+C, device-off, or a
transport failure. Ctrl+C sends tuner off before checked release. A physical
off notice ends the stream without echoing tuner off. A physical on notice
shows the device state and leaves the tuner worker closed until explicitly started. Text samples show
signed cents by default. Use
`--analog` for a meter or `--json` for one object per line, with `unit` and
`event` on each record. A terminal stop record follows checked release.
Ctrl+C requests a stop. Basic Follow and the tuner use the existing setup,
read and cleanup messages. With a PODxt Live draft, Follow replays the supplied
tone in one working-buffer frame when the device selects the addressed channel.
Clean physical selections produce no Program Change echo. The startup backup
choice still runs after identity and before Follow begins.

Native verification is pending.

### Live edits

[#359](https://github.com/guirossibrum/VariaxWorkbench/issues/359) exposes
the PODxt Live 3.01 editor's checked controls and settings.

```sh
variax-workbench device stage podxt drive 64 --yes --confirm
variax-workbench device edit podxt drive 64 --yes --confirm --json
variax-workbench device edit podxt gate-threshold -35 --yes --confirm
```

Use either command's `--help` to list the controls and value formats. Both
commands require `--yes` for device access and `--confirm` for the selected
operation. Use `--unit ID` from `device list` when several PODxt units match.
The native route must still admit that attachment.

`stage` reads and validates the target against the current playing tone and
its model packs. The preview ends with the command without writing an edit.
`edit` is a separate request. It takes a fresh snapshot, uses the live panel's
checked controller path, and reports read-back after checked release.
The reported values use controller encoding. A changed working buffer is an
unsaved draft and can be lost when changing channels or powering off. The
command does not store presets, change channels, or replay drafts.

Use `--cancel` on its own to exit before discovery. Ctrl+C requests
cancellation and checked release. If an edit may already have reached the
unit, read the playing buffer before retrying or restoring. The CLI does
not automatically restore or resend after an interrupted or mismatched edit.
Hardware verification is pending.

#### PODxt Live staged edit session

[#367](https://github.com/guirossibrum/VariaxWorkbench/issues/367) adds staged
Apply, playing-snapshot Undo and local discard decisions. Run
`variax-workbench device edit-session podxt` for stdin or supply a script
path. Place `--unit ID` before the script path when multiple units match.

```text
stage drive 64 bass 55
stage treble 72
apply --yes --confirm
pending
undo --yes --confirm
quit
```

Stage validates command syntax and collects targets locally. Restaging a
control replaces its prior value. Apply reads the playing tone and packs,
validates the controls together, and sends the same staged working-buffer
transfer as the live panel. On the retained receiver it reports requested and
observed values without releasing the route, using the panel's read-back. The
one-shot path attempts controller-based Undo if read-back is partially applied.
A failed Apply leaves its controls staged. On cancellation or an unverified
read-back, inspect the playing buffer before another send.

For the ordinary PODxt live stage, use `history undo --yes --confirm`,
`history redo --yes --confirm` or
`history revert-to-original --yes --confirm` in the device edit session.
The session restores changed controls through the direct encoder. Model
changes use their ordinary merge and keep amp defaults off during restoration.
On Linux and macOS, a pending `history undo` can be requested or cancelled
while a direct send is in flight. Neither route cancels an Undo that has already
begun sending.

Live also applies observed controller notices and the same notification reads as
the editor. When a physical channel change has no session library image, it
invalidates the playing tone; use `recover --yes` before editing.

Apply, Recover, whole-tone and edit-buffer transfers use the retained receiver
and the GUI's operation order. Switching to Edit mode keeps the same receiver
available for staged controls; ending the edit session releases it.

Enter Live or Recover reads a new baseline. The GUI also resets the addressed
channel’s history after a fresh read or verified store. The staged Locker has
local `locker-history undo`, `locker-history redo` and
`locker-history revert-to-original` commands.

Undo restores the snapshot captured before the first successful Apply. A
changed attachment, playing channel, pack set or externally edited tone
blocks the send. Apply and Undo use the shared G6 gates and can change only the
playing buffer.

Use `locker-stage BUNDLE VERIFIED_BACKUP` to compare a fixed three-bank
L6BA against a complete saved PODxt Live backup and stage every slot
locally. `pending` shows the same kinds of unsaved work as the desktop close
dialog. Use `discard staged --confirm`, `discard drafts --confirm` or
`discard locker --confirm` to drop the corresponding local work. To discard
one staged Tone Locker slot, use `discard locker-slot SLOT --confirm` with a
channel name or a quoted setup label such as `"AMP 1"`. Discarding a retained
channel draft leaves the tone playing. Replace the consent flags
with `--cancel` to cancel a send or discard. Quit refuses pending work and
keeps the session open. Ending input with pending work reports a failure.

Hardware verification is pending.

[#361](https://github.com/guirossibrum/VariaxWorkbench/issues/361) adds a
confirmed Variax working-buffer update to the shared editor session.

```text
open variax "my model.vwm"
variax edit --name "Stage draft"
variax live-edit --yes --confirm
variax live-edit --cancel
```

Stage local edits before submitting a send. Submit after each change to
hear the intermediate results. The first send after opening or explicitly selecting a slot uses a full
upload. A same-slot update on the same attachment uses a
difference, or CC 79 when only the tone position changed. Enabling or
disabling Alternate Tuning sends a muted difference when words change,
followed by one unmuted full upload. An unchanged draft
produces no send. On the same attachment and slot, an edit that changes only
tuning values while Alternate Tuning is disabled sends nothing. Live Undo,
Redo and Revert to Original likewise apply these changes locally (#514).
The editor command has no debounce, difference ACK wait
or program read-back. To audition a draft after a physical selection, select
its destination with `variax select BANK SLOT` and submit `variax live-edit`.

Use `--unit ID` from `device list` when several Variax units match. USB live
edit uses the shared editor routes on Linux, macOS and Windows. On a relay it
verifies both the PODxt Live and the guitar. The Variax 500/700 live-edit,
Write selected, Sync and String Volume commands each use their family
switch. See the [switch page](switch-state.md) for availability and
[#683](https://github.com/guirossibrum/VariaxWorkbench/issues/683) for offline coverage.
The command checks the desktop's recorded backup. Program sends use the
shared rendering profile and optional Workbench reference.
`--yes` allows device access and `--confirm` authorizes the working-buffer
update. Ctrl+C requests a stop and checked release. If a send stops
partway through, check the active guitar model before retrying.

A send leaves the document's pending changes intact. Close and
Quit still require a save or explicit discard for a dirty draft. The
shared live-edit switch controls access in this build. Hardware verification is pending.
The Linux command uses the same Variax 500/700 working-buffer admission as
the editor ([#677](https://github.com/guirossibrum/VariaxWorkbench/issues/677)).
See [switch state](switch-state.md) for availability. Native macOS and Windows
CLI live edits for this profile are tracked in [#683](https://github.com/guirossibrum/VariaxWorkbench/issues/683).
Stored-preset workflows are covered under [Stores](#stores).

#### PODxt editor edit buffer (#393)

Use `device edit-session podxt` for the desktop File actions → Edit
Buffer commands. Use `help` in the session to list the actions.

| Desktop action | Session command |
| --- | --- |
| Get Edit Buffer | `get-edit-buffer --yes --confirm` |
| Send Edit Buffer | `send-edit-buffer --yes --confirm` |
| Copy Current Tone to Swap Buffer | `copy-to-swap` |
| Paste Swap Buffer to Current Tone | `paste-from-swap --yes --confirm` |
| Swap Current Tone with Swap Buffer | `exchange-swap --yes --confirm` |

For a dirty manual tone, put `--discard`, `--keep-current`, or
`--save-to FILE` directly after `get-edit-buffer`. Save creates a new
file. Cancel, failed Save, or omission of a decision for a dirty manual
tone resends the outgoing tone. The reply arrives before the decision is
applied. When the session already knows the installed packs, Get reports
any model substitutions and prints the original Model Packs link.
Copy and an empty Swap Buffer act locally and require no flags.
A local edit-buffer draft is reported by `pending` and may be discarded
with `discard manual --confirm`.

The same attachment identity, checked release and enabled #393 switch
apply in both interfaces. Connected Get, Send and applying Swap still need
hardware verification. Merge runs through the original notification and direct-gesture paths
in Follow and the `direct` session commands. It copies the working
models locally and marks the associated librarian slot unsynchronized. The
backup-bound #222 test and automatic draft replay have separate
procedures and build switches. [Message trace](reference/podxt-edit-buffer-parity.md).

#### PODxt targeted patch transfers and setup saves (#395)

Use the cached Tone Locker image and the active PODxt editor tab in a
Workbench session.

```text
podxt device-locker get-current-patch 2A --yes --confirm
podxt device-locker send-current-patch 2B --confirm
podxt device-locker save-amp-setup --confirm --stage
podxt device-locker save-amp-setup --confirm --write --yes
podxt device-locker save-fx-setup fx:1 "Stage FX" --confirm
podxt device-locker get-current-patch --cancel
```

Targeted Get preserves the active tab's name, copies the cached Tone's
models and targets the working buffer. Targeted Send stages the Tone
destination for Sync. Amp Setup uses the current amp's fixed slot and
retains its name. With `--stage`, it records the edit locally. The
separate `--write --yes` decision requests a G7 store and needs the
confirmed destination. FX Setup stages for Sync and uses the existing
slot name when the name argument is omitted. A single `--cancel` after
any action leaves the library and current patch as they were.

Attach the Tone Locker with an explicit device read before requesting a
native send. Both send routes are enabled through their separate switches. See [P08](reference/original-parity-history.md#podxt-targeted-patch-transfers-and-setup-saves-395).

#### PODxt Librarian setup apply and bundle replacement (#406)

```text
podxt device-locker apply-setup amp:1 --yes --confirm
podxt device-locker apply-setup fx:4 --yes --confirm --packs 0x0f
podxt device-locker model-packs
podxt device-locker stage-bundle PATH --confirm
```

Setup apply uses the cached setup and the active PODxt tone. It sends one
working-buffer upload under the #395 switch. The optional pack mask
uses already known device information. The consent flags cover continuing
with substituted models. The desktop's Buy Model Packs button opens the
same informational URL used by Get Edit Buffer. Bundle replacement marks every
slot for Sync. Locker status, copies and bundle export use the complete
in-memory names and file metadata until the next applicable device read.
[Original flow](reference/original-parity-history.md#podxt-librarian-setup-apply-and-device-image-406)

#### PODxt session modes, tone recovery and Device Check

[#373](https://github.com/guirossibrum/VariaxWorkbench/issues/373) adds these
commands to `device edit-session podxt`.

```text
enter-edit
tap-tempo 500
apply --yes --confirm
enter-live --yes
control drive 64 --yes --confirm
tap-tempo 600 --yes --confirm
recover --yes
resend-whole-tone VERIFIED_BACKUP --yes --confirm
replay-draft VERIFIED_BACKUP --yes --confirm
end-edit-session --confirm
```

- Staged editing tools are off by default in the desktop editor. The
  equivalent CLI commands are explicit. A session starts in Edit.
  `tap-tempo` takes the elapsed milliseconds between
  two taps, from 250 to 2000. Edit stages the resulting tempo for Apply. Live
  uses the panel's checked controller write for `control` and `tap-tempo`.
- `load-amp-defaults on|off` sets the direct amp selector mode for this
  session. It starts on. The direct editor sends CC 11 with the option on
  and CC 12 with it off. Select controls with `direct set KEY VALUE` or
  `direct choice KEY ID`, using the playing model and installed packs.
  `direct tap INTERVAL_MS` accepts intervals from 1 to 2399 ms and bounds
  the resulting tempo to 30–240 BPM. `direct eq-band BAND FREQUENCY GAIN`
  sends frequency before gain. `direct reset-eq` uses one complete edit
  buffer. Each direct send requires `--yes --confirm` and shares the
  desktop switch introduced by
  [#410 decision 1](https://github.com/guirossibrum/VariaxWorkbench/issues/410).
- `linked-variax panel none|electric|acoustic|bass` selects the linked
  control panel locally. In file sessions, select a PODxt Live tone to use
  `podxt variax-panel FAMILY` and edit its fields with `podxt edit`. In a device session,
  `linked-variax model ORDINAL --yes --confirm` and
  `linked-variax tone VALUE --yes --confirm` use the electric playing-buffer
  controls and their separate enabled [#392 switch](test-cards/podxt-linked-variax-test-card.md).
  Model uses the original ordinal (0–110) and Tone uses a raw 0–127 value.
- `enter-live` reads the playing tone first. `enter-edit` changes the local
  mode. `recover` takes a verified read of the playing buffer on the same
  attachment and refreshes the session. A different playing channel sets a
  new Undo snapshot. Apply or discard staged controls before either read.
  `end-edit-session` clears the snapshot and staged controls, returns to Edit
  and retains channel drafts for the pending-work decision.
- Whole-tone resend uses the last verified playing tone. Replay uses a
  retained draft on the current attachment in Live mode for the already
  playing channel. Both use the panel's whole-tone transfer, verify a
  complete library backup against the stored slot before sending and verify
  the entire playing tone afterward. The whole-tone resend switch stays closed because these checks go beyond
  the original working-buffer sequence. The separate parity replay is
  tracked in [#452](https://github.com/guirossibrum/VariaxWorkbench/issues/452). Each send accepts `--cancel` by itself.
- `UiAction::PodxtEdit` and `podxt/SendControl` use the existing `device edit`
  and `device edit-session` workflows because both already accept the typed
  live controls, including model choices. File edits use `podxt edit`.
- The offline `session` represents close-time amp choice and four-band EQ
  reset as explicit file edits. Use `podxt edit --choice AMP_MODEL ID` or
  `podxt edit --reset-eq --confirm` before closing to apply the change. Omit
  the command to discard the unapplied choice. The terminal applies each
  edit when issued and has no pending selector dialog. Close still checks
  for unsaved file edits and accepts the existing Save Copy or discard.

```sh
variax-workbench device try-current-tone --yes --confirm
```

Device Check Try uses the desktop's temporary PODxt edits and verifies
restoration of the affected controls. Use `--unit ID` if multiple PODxt Live units match. A stop
requested after the operation begins lets restoration and checked release
finish before returning the result. There is no Program Change or store.

The Variax manual send is listed under [Variax playback and backup](#variax-playback-and-backup).

POD HD500X `SendControl` is catalogue-only. The current HD500X implementation
supports offline file editing and has no eligible live control route.

### Recall

The PODxt Live sidebar selection from
[#386](https://github.com/guirossibrum/VariaxWorkbench/issues/386) is available
as a single Program Change. The GUI suppresses a repeat selection only when
its current playing channel is verified ([#583](https://github.com/guirossibrum/VariaxWorkbench/issues/583)). The standalone CLI has no retained playing-channel evidence, so it follows the unverified selection path without adding a read. The CLI verifies the PODxt Live identity on the
selected route and reports `sent` after checked release. Switching leaves
unsaved hardware tweaks behind. Both consent flags are required.

```sh
variax-workbench device select podxt 5B --yes --confirm --json
```

[#354](https://github.com/guirossibrum/VariaxWorkbench/issues/354) adds
confirmed saved-channel recall for PODxt Live firmware 3.01 in supported USB
builds.

```sh
variax-workbench device recall podxt 5B --yes --confirm --json
```

Use `--unit ID` from `device list` when multiple PODxt units match. The
native route still has to admit the attachment. `--yes` allows device access
and `--confirm` authorizes selecting the named channel. Both are required.
The command refuses unsaved playing-tone edits before Program Change. It
reports the verified channel, tone name and the linked Variax setting in
the PODxt tone after checked release. The setting describes what the tone
can recall. Physical guitar state requires its own read. Ctrl+C requests a
stop and checked release. After an incomplete or interrupted switch, check
the playing channel before trying again.

Hardware verification is pending.

[#371](https://github.com/guirossibrum/VariaxWorkbench/issues/371) adds explicit
discard confirmation and the Tone Locker's read-only channel review.

```sh
variax-workbench device review-locker-channel podxt 5B --yes --confirm
variax-workbench device review-locker-channel --cancel
variax-workbench device recall podxt 5B --yes --confirm --discard-playing-edits
variax-workbench device recall --cancel
```

The review reads the addressed saved tone and reports the same linked-guitar
warning as the Locker when the destination's link differs. To leave a playing
draft behind, explicitly add `--discard-playing-edits`. The shared recall
transaction checks that the playing channel, tone and model packs still match
the confirmation before switching. If they change, the decision expires. Use
`--cancel` by itself to dismiss the review or keep the playing tone before
discovery. Each invocation ends after checked release.

The desktop preset buttons use single-message selection from
[#388](https://github.com/guirossibrum/VariaxWorkbench/issues/388). The
matching command takes a bank name and slot 1–5.

```sh
variax-workbench device select variax "T-Model" 1 --unit variax:… --yes --confirm --json
```

The command checks the PODxt Live identity, then verifies the Variax identity
on the same guitar link it uses to send one Program Change. Both links use
the selected USB attachment and one rig lease. The command reports `sent`
after a successful transfer and checked release. Before USB access it
requires consent, explicit confirmation and the same compile-time approval
as the desktop. [Test card](test-cards/variax-preset-select-test-card.md).

[#358](https://github.com/guirossibrum/VariaxWorkbench/issues/358) adds
stored-guitar recall and checked PODxt-linked model recall.

```sh
variax-workbench device recall variax "T-Model" 1 --yes --confirm --json
variax-workbench device recall variax-linked 1B --yes --confirm --json
```

- Use the `variax:…` unit ID when multiple guitars are listed. Both commands
  require `--yes` for access and `--confirm` for selection before discovery.
- Checked stored recall requires a verified backup, continuous same-attachment
  evidence for the starting slot, and exact synchronized images of both slots.
  Its dedicated switch remains closed pending native slot evidence. A changed
  guitar buffer blocks the recall, with no upload fallback from the CLI.
- Linked recall uses the PODxt Live channel transaction from the editor.
  It checks the playing tone for unsaved edits, requires an independently
  identifiable saved link on both channels, and verifies guitar metadata
  after the same 10-second settling interval as the linked-recall probe.
  Guitar readback is scoped to the documented F-T-Model 1 and F-Chime 1
  expectations. Selecting the already playing channel with a matching
  guitar verifies it without a Program Change.
- If verification fails or the command is cancelled after a linked selection
  may have been sent, it makes one checked return attempt when the attachment
  and tones still match. It verifies the original PODxt tone and guitar
  metadata and reports a failed return when either verification fails.
  A failed checked release stops further activity. The linked app switch
  remains closed because these diagnostic checks exceed original recall. Neither workflow stores a preset.


### Stores

[#360](https://github.com/guirossibrum/VariaxWorkbench/issues/360) covers
the Tone Locker's original-tone store to a single PODxt Live slot.

```sh
variax-workbench device store podxt 17B /path/to/podxt-backup --yes --confirm
```

Choose a tone slot from 1A to 32D. Supply the complete manifest-verified
PODxt Live library backup. The selected slot and `--confirm` authorize the
slot-specific store of its own backup bytes. Use `--unit ID` when multiple
PODxt Live units match, and `--json` for a structured result.

The shared #222 switch is enabled. The Tone Locker and CLI use the
same switch, gates and backup validation. The Tone Locker path verifies PODxt
Live identity and compares the addressed slot with its backup entry before
dispatch. The [#222 test card](test-cards/podxt-store-test-card.md) describes the verification sequence. Ctrl+C can cancel before dispatch. After dispatch, the
procedure waits for the receipt and verifies the addressed read-back before
checked release. A missing receipt stops the transaction at seven seconds and
reports that the slot state is unknown. Leave the rig untouched and report the
result. Native CLI verification is pending.

[#371](https://github.com/guirossibrum/VariaxWorkbench/issues/371) covers
the current-tone store and both backup verification actions.

```sh
variax-workbench device review-current-store podxt --yes --confirm
variax-workbench device verify-current-store-backup podxt BACKUP_DIR --yes --confirm
variax-workbench device verify-whole-tone-backup podxt BACKUP_DIR --yes --confirm
variax-workbench device store-current podxt 17B --yes --confirm
variax-workbench device review-current-store --cancel
```

Review reports the playing tone and its channel. Both verification commands
validate the complete manifest and select the playing channel's entry. The
current-store check also prepares the playing tone as the candidate. The
whole-tone check verifies backup evidence for resend and finishes after
checked release. Each invocation verifies independently and retains no
permission for a later invocation. Use `--unit ID` when more than one
PODxt Live is listed. `--json` is available for each device operation.

Store requires the explicitly named channel to match the playing channel.
The shared replacement-store switch is enabled. The admitted procedure rechecks
the playing tone and verifies exact read-back after the receipt. An optional
explicit backup adds comparison with its addressed slot entry. Ctrl+C requests
a stop before dispatch. The receipt and read-back finish after dispatch.
Use `--cancel` by itself on `review-current-store` or `store-current` to close
the review before discovery. Native verification is pending.

PODxt original setup stores remain under
[#316](https://github.com/guirossibrum/VariaxWorkbench/issues/316).

[#370](https://github.com/guirossibrum/VariaxWorkbench/issues/370) adds
PODxt Tone Locker staging to `variax-workbench session`. [#394](https://github.com/guirossibrum/VariaxWorkbench/issues/394) aligns the Locker device transactions with Line 6 Edit.
Use `session --help` for the Locker command list. Windows Locker Sync uses
the same block and checked release over WinUSB. The desktop Locker uses
Refresh to load its baseline. The [WinUSB route switch](switch-state.md) is closed and Windows hardware
verification is pending ([#687](https://github.com/guirossibrum/VariaxWorkbench/issues/687)).

```text
podxt device-locker load-backup ./podxt-backup
open podxt Rehearsal.l6t
podxt device-locker stage-editor 1A
podxt device-locker rename 1B "Second tone"
podxt device-locker queue sync
podxt device-locker prepare batch
podxt device-locker store batch --yes --confirm
```

Use an offline backup or explicitly read the slots with
`podxt device-locker read 1A 1B --yes --confirm`. Add `--unit ID` from
`device list` to each device command when several units match. The first
connection binds the session's Locker to that attachment. Use slots 1A–32D,
`amp:N` and `fx:N` (one-based). A fixed L6BA stages every slot against
a complete three-bank baseline. File drops, device copies and the clipboard
stage changes against the addressed slot, preserving unassigned device bytes.
`open SLOT` opens a separate editor tab. Use `save-as FILE` for a file copy.

`queue selected` queues the selected slot. `queue slots SLOT... --confirm`
queues a specified subset, matching the Sync checklist. `queue sync` queues
all modified slots. Use the slot name in `prepare` and `store` for a single
queued slot or `batch` for the whole queue. Prepare uses the loaded slot
baseline for each staged edit. Store takes one confirmation,
sends every selected slot in bank order, then sends one commit and waits for
the device's result. After checked release, the stored-slot image uses the
acknowledged payload with the full in-memory document retained. When the CLI Locker represents a current device
patch, supply its loaded tone channel as `--current SLOT`. After the commit
acknowledgement, Sync sends one PC for a synchronized patch or sends its
unsynchronized edit buffer. `STORE_OWNER_APPROVED` and
`PODXT_REPLACEMENT_STORE_OWNER_APPROVED` are enabled.
`SETUP_STORE_OWNER_APPROVED` remains disabled (#316).
Ctrl+C before dispatch cancels. During dispatch it commits the slots already
sent, and the unsent changes remain staged. A silent or uncertain store
retains the edits and stops further device access in that session.

`revert selected|staged --yes --confirm` and
`revert slots SLOT... --yes --confirm` read the specified modified slots
back from the device. `discard selected|staged --confirm` drops only local
staging. `save-bundle OUTPUT` is the Librarian's Get Bundle and exports the
current image, including staged changes. `backup-device OUTPUT --yes --confirm`
reads a fresh three-bank bundle to a new file. `cancel` clears preparation
and queue, leaving the changes staged.

[#364](https://github.com/guirossibrum/VariaxWorkbench/issues/364) adds
Variax Write to device, Read unmodified, Revert, and Sync on the supported
Linux USB route through a PODxt Live. Their typed action entries also apply
to macOS with USB support. On macOS, all four commands support PODxt Live
VDI and the standalone Variax USB Interface. On Windows, the same four
typed entries cover the standalone Variax USB Interface through WinUSB.
A Variax 500/700 uses the same four entries when its
[local switches](switch-state.md) are open; Read unmodified and Revert follow
the Write to device and Sync switches. In the app, Write to device and Revert
are in **Model actions** and in the slot menu.
On a Variax 500, Write to device, Read unmodified and Sync of one model
passed on hardware from the app; the CLI entries and the other paths are untested on
hardware. [#669](https://github.com/guirossibrum/VariaxWorkbench/issues/669) · [#670](https://github.com/guirossibrum/VariaxWorkbench/issues/670)

The same typed command entries cover Windows VDI through the
[WinUSB route switches](switch-state.md). Offline transcripts cover device
status, current settings, backup, library download and these four library
commands. Windows VDI hardware is untested.
[#662](https://github.com/guirossibrum/VariaxWorkbench/issues/662)

```sh
variax-workbench device write-to-device variax DRAFT.vwb --slot 2 0 --yes --confirm
variax-workbench device sync variax DRAFT.vwb --slot 2 0 --slot 2 1 --yes --confirm --json
variax-workbench device sync variax DRAFT.vwb --bank 2 --yes --confirm
variax-workbench device read-unmodified variax DRAFT.vwb NEW.vwb --slot 2 0 --yes --confirm
variax-workbench device revert variax DRAFT.vwb NEW.vwb --slot 2 0 --slot 2 1 --yes --confirm
```

The draft is a fixed 12-bank Variax library. Banks and slots are zero-based.
Supply every slot explicitly and add `--unit ID` from `device list` when
several guitars match. `--yes` consents to device access. `--confirm`
confirms changes to the named positions. Read unmodified and Revert reload
those positions from the guitar and save a new copy after checked release.
The input file is preserved. The last position read or verified is left
playing.

Write and Sync use separate enabled switches. Select model positions with
`--slot` and bank names with `--bank`. Supply an optional verified library
baseline to have Sync filter unchanged selected models. Preset stores mark
a slot complete on the editor acknowledgment. Bank-name writes use the
Workbench 1.75 send sequence. If the outcome is uncertain, the command stops
and reports remaining pending rows. Ctrl+C requests a stop and checked
release. Each command also accepts `--cancel` by itself.

### Variax playback and backup

| Path | CLI | Build availability |
| --- | --- | --- |
| Manual Send Edit Buffer | In `session`, `variax send-edit-buffer [--unit ID] --yes --confirm` | Enabled on the supported Linux USB route. Sends one full working buffer. |
| Get Edit Buffer playback | `device download variax --adopt-edit-buffer --yes --output FILE` | Enabled on the supported Linux USB route. Reads settings, uploads the model to the working buffer and saves a new file. Use `--edit-buffer` for a read-only capture. |
| Save Backup Bundle | `device download variax --backup-bundle --playing-model FILE --yes --output NEW.vwb` | Enabled on supported routes. Reads with DSP active, saves the new bundle, then plays the supplied working model. Supply `--playing-slot BANK SLOT` to return to a synchronized slot. |
| Refresh playback | `device download variax --refresh --playing-model FILE --yes --output NEW.vwb` | Enabled. Refresh restores the supplied working model before post-task playback. Startup uses Program Change by name only on a bank-boundary stop. The checked `--library` download remains available. |
| Write and Sync playback | Add `--playing-slot BANK SLOT` or `--playing-model FILE` to Write, Sync, Read Unmodified or Revert | Playback flags are enabled. A clean stop during Write or Sync finishes the active patch, then reselects the positioned current model and skips post-task playback. Consent and confirmation still apply. |
| Open and audition a model | In `session`, `variax open FILE [OPEN OPTIONS] --audition --yes --confirm [--unit ID]` | On supported Linux USB, sends one full working buffer before opening the model in the active tab. Without `--audition`, Open is local. For a dirty standalone model, place `--cancel` before the confirmed audition options to restore the retained draft. A plain `--cancel` sends nothing. |
| Librarian audition | In `session`, `variax library audition BANK SLOT [--unit ID] --yes --confirm` | Enabled on the supported Linux USB route. To restore the working buffer retained before audition, use `variax library audition --cancel [--unit ID] --yes --confirm`. A successful Send Edit Buffer or live edit in the same tab establishes the baseline for that route. Without a retained baseline, the restore sends nothing. Plain `--cancel` records a decline without device access. |
| Follow draft replay | `device follow variax --yes --draft FILE --confirm [--backup DIR] [--if-unsaved save|discard|cancel] [--startup-backup [DIRECTORY] | --skip-startup-backup]` | A `.vwb` replays modified library slots without prompting. A standalone `.vwm` follows without prompting while clean; when dirty, interactive Follow asks Save, Discard or Cancel, and non-interactive Follow requires `--if-unsaved`. Save and Discard return to the parked library and follow the new slot; Cancel replays the retained standalone model. The held session downloads the guitar library as the baseline when needed and prints program progress. Startup backup is offered after identity on the checked connection; accepting it defers Follow until after release and backup. Basic Follow remains read-only. |

The enabled paths have offline transcript coverage. Hardware verification is
pending. Banks and slots are zero-based. Save Backup Bundle writes a settings
bundle. Use `device backup variax --full` for the verified G5 full-program
backup. [#460](https://github.com/guirossibrum/VariaxWorkbench/issues/460) · [#463](https://github.com/guirossibrum/VariaxWorkbench/issues/463)

### Catalogue only capabilities

The owner approved exemptions for 37 of the 80 catalogue rows originally
grouped in #372 and kept 43 pending. Each operation in the table applies to
every listed family selector. **Family row** means the profile entry itself.
[Owner decision](https://github.com/guirossibrum/VariaxWorkbench/issues/372#issuecomment-7258730735)

| Family selector | Operations or family row | Rows | Status and reason |
| --- | --- | ---: | --- |
| `variax`, `podxt`, `workbench-hd`, `jtv`, `hd500x` | `FlashFirmware`, `ResetDevice` | 10 | **Exempt.** The owner keeps device firmware installation and reset outside current product scope. Offline firmware inspection is a separate workflow. |
| `variax`, `podxt`, `workbench-hd`, `jtv`, `hd500x` | `InstallModule` | 5 | **Exempt.** The static matrix declares a physical installation operation. The app has no defined module-install workflow. |
| `variax`, `workbench-hd`, `jtv` | `OpenPodPreset`, `EditPodPreset` | 6 | **Exempt.** These are POD-family file workflows. The guitar profiles have no cross-family codec or conversion contract. |
| `podxt`, `hd500x` | `OpenGuitarPreset`, `OpenGuitarBank`, `SaveGuitarCopy`, `ApplyFamilyMath` | 8 | **Exempt.** Guitar files and original Variax coefficient identity belong to the guitar family. |
| `variax`, `podxt`, `workbench-hd`, `jtv` | `InspectOfflineDeviceDescriptor` | 4 | **Exempt.** Windows descriptor inspection is specific to HD500X. |
| `workbench-hd` | **Family row** | 1 | **Implemented.** `preset inspect` shares the desktop file preview (#524). |
| `workbench-hd` | `OpenGuitarPreset` | 1 | **Implemented.** Load and edit a WB2P draft locally with `workbench-hd edit` (#525). |
| `jtv` | **Family row**, `OpenGuitarPreset` | 2 | **Tracked pending.** The model-specific profile needs independent verification. |
| `workbench-hd`, `jtv` | `OpenGuitarBank`, `SaveGuitarCopy`, `ApplyFamilyMath`, `InspectFirmware` | 8 | **Tracked pending.** Register each family's offline workflows as its bank, save, math and firmware operations become available to users. |
| `workbench-hd`, `jtv` | `ReadInstalledUsbComponent`, `SwitchBank`, `EnumerateUsb`, `OpenMidi`, `SendControl`, `BindDriver` | 12 | **Tracked pending.** Each family needs verified model identity and an eligible native route or connection lifecycle for the operation before app and CLI integration. |

The current catalogue includes 33 exempt rows. Recorder operations were removed under #702.
The later HD500X `SendControl` row also remains pending under #372. See
[live edits](#live-edits) for its scope.
