# Workbench CLI

Extract the Linux tarball and run the CLI from the extraction directory.

```sh
tar -xzf Variax-Workbench-linux-x64.tar.gz
./linux-apps/variax-workbench --help
```

With a private owner build, the executable is `./linux/variax-workbench`
inside the delivery directory. Run by path or put the directory containing
the executable on your `PATH`.

On macOS, copy **Variax Workbench.app** to Applications and follow the disk
image's **How to open.txt** to authorize it. In Terminal, use the following executable inside
the app bundle.

```sh
'/Applications/Variax Workbench.app/Contents/MacOS/variax-workbench' --help
```

For the examples below, use `variax-workbench` from your `PATH` or substitute
the executable's path. Start with `variax-workbench --help`, then use
`DEVICE_OR_GROUP --help` or `DEVICE_OR_GROUP COMMAND --help` for exact
arguments. Generate the complete action inventory with
`variax-workbench coverage`. See the [generated inventory reference](../cli-coverage.md#generate-the-action-inventory)
for how to read it and find the remaining parity work.

## Device selection and consent

`device list` prints OS-observed unit IDs without sending device messages.
The PODxt Live and the Variax attached through it have separate logical IDs.
An observed route is a candidate until identity is verified. A command can
select a single eligible unit by family. If several units match, add
`--unit ID` using the ID of the intended family from the current list. Use
`device capabilities` for the offline catalogue and `device status FAMILY
--yes` for verified information about a connected unit.

The terminal offers the shared per-family library backup on the first
verified connection through `device status`, `device read-current`,
`device podxt-diagnostic`, `device download` standalone or inside `session`,
guided `device check`,
`device tuner`, and `device follow` with or without a draft. The offer also
follows checked release for successful standalone PODxt Live operations.
These include `device select podxt`, `device recall podxt`,
`device review-locker-channel`, `device review-current-store`,
`device verify-current-store-backup`, and `device verify-whole-tone-backup`.
It also follows successful `device edit podxt`, `device stage podxt`,
`device try-current-tone`, `device store podxt`, and `device store-current podxt`.
Stores reach the offer after the addressed read-back and checked release.
Inside an editor session, `podxt device-locker read SLOT... --yes --confirm`
offers the backup after the named slots have been read and the attachment released.
`podxt device-locker revert slots SLOT... --yes --confirm` offers it after a
complete revert and checked release, using the same explicit choice flags.
Enter **y** to back up, **n** to remember Skip, or press Enter to decide later. After **y**,
press Enter to save under `Documents/Rig Check/backup/` or enter a custom
directory. Scripts can pass `--startup-backup [DIRECTORY]` or
`--skip-startup-backup`. A non-interactive command without either option
prints an advisory to stderr and defers the choice. Streams report a completed
or partial backup before sending normal stream events.

Variax preset selection and linked recall have no startup backup offer.
A switching backup requires continuous evidence of the exact active saved
slot on the verified attachment through the sweep and checked return.
A sent Program Change or matching model metadata cannot supply that evidence.

```sh
variax-workbench device status podxt --yes --startup-backup
variax-workbench device status variax --yes --skip-startup-backup
```

Inside `session`, put the startup choice on the `device download` line. A
script keeps reading session commands after the offer, and a failed backup
leaves the completed download available to `open-downloaded`. Backup prompts
and results use stderr, including when download progress uses `--json`.

For PODxt `--startup-refresh`, a dirty active file requires an explicit
`--if-dirty save`, `--if-dirty discard`, or `--if-dirty cancel`. The choice
occurs after the program read has released the link and before the edited-state
read. Save replaces an eligible open tone file; use `--dirty-save-as FILE` for
a new non-overwriting copy. Cancel sends the open tone to the working buffer
and leaves the file selected. Without a choice, the command stops before the
edited-state read.

A verified backup is available to the desktop through the shared library
preferences. To back up on demand after a decision, use `device backup`.


Device access defaults to No. Give `--yes` for access where the command's help
offers it. Give `--confirm` when asked to confirm the named change, such as
recalling a channel, applying a working-buffer edit, or storing a preset.
Some commands need both. `--confirm` also applies to destructive file
actions where indicated. `device check` prompts for consent separately at
each step. Real Rig Check prompts at the start and at each step, with
additional typed confirmation for saves.

Commands that show `--cancel` in their help provide a way to back out before
they open a file or device. For example, `device recall --cancel` keeps the
playing tone and `file copy INPUT --cancel` skips the copy. For an active
Follow or tuner session, Ctrl+C requests a stop and checked release. For an
interactive Real Rig Check, type `stop` and press Enter.

Hardware support depends on the build, the verified route and the action's
gates and per-operation switches. The public offline profile provides file
workflows and Rig Check Practice. A supported USB profile can offer device
actions. A closed switch refuses the action even when both flags are present.
A running device action can finish with incomplete evidence after release.
Read its result and preserve partial backup or report files for review.

## Workbench HD factory bundle

Place a local copy of `FactoryPresets.bun` in the `workbench-hd` folder under
the app's data directory. The desktop reads it on startup and shows the preset
names in a read-only preview in a new Workbench HD tab. Open a bundle as a
file to edit its presets and save a new copy. Inspect the factory library with
`variax-workbench workbench-hd factory DATA_DIR`. The CLI lists the names in
bank and slot order.

## Workbench HD session files on quit

Use `variax-workbench workbench-hd quit DATA_DIR --yes` to consent or
`--decline` to skip both writes. Under `DATA_DIR/workbench-hd/` the command
uses a validated cached `LastGuitarPresets.bun` and existing
`AltTunings.dat`. For a separate retained snapshot, pass
`--source-dir DIR` to read those same filenames under `DIR/workbench-hd/`.
The destination directory must already exist.

Each available file is written independently in baseline-then-tuning order.
Existing destinations are preserved and both outcomes are printed. With
`--yes`, invalid input or a failed write produces a failing exit status after
both outcomes are printed. Missing sources are skipped.

## Recipes

### Back up both libraries

With one eligible rig, the backups go into dated folders under
`Documents/Rig Check/backup/`. Pass `--output DIRECTORY` to choose another
parent folder. Diagnostics uses `Documents/Rig Check/log/` and Real Rig
Check saves new reports in `Documents/Rig Check/report/`. Commands that
take an explicit file still use the path you give them.

```sh
variax-workbench device list
variax-workbench device backup podxt --yes --json
variax-workbench device backup variax --yes --json
```

Device backup writes the current item and count to standard error as it runs.
The final report on standard output includes the outcome, captured counts and
saved folder, including the folder for a partial backup. With `--json`,
standard output remains a single JSON report.


The PODxt backup reads stored tones and setup banks. The Variax settings
backup switches presets to read the library and attempts to return to the
original selection. On supported builds `--full` requests the separate
Variax backup with raw images. Check both the exit code and the backup
result's `complete` flag before relying on the backup. See the [backup procedures](../cli-coverage.md#device-reads).

### Recall a channel during a set

PODxt Live tone channels run from `1A` through `32D`. You can preview the
saved channel, including its linked-guitar warning, before recalling it.

```sh
variax-workbench device review-locker-channel podxt 5B --yes --confirm
variax-workbench device recall podxt 5B --yes --confirm --json
```

A channel can recall a linked Variax model. Save or resolve working-buffer
edits before recall. Use `--discard-playing-edits` only to explicitly replace
unsaved playing-tone edits. The [recall guide](../cli-coverage.md#recall) covers
standalone and linked Variax recall.

### Prepare A/B variants on disk

Use an existing Variax model or PODxt tone. Each command writes a new file.
File-edit control keys are shown by `podxt controls` and `variax edit --help`.

```sh
variax-workbench variax edit original.vwm --name 'Version A' --output A.vwm
variax-workbench variax edit original.vwm --name 'Version B' --tuning-preset 'Drop D' --output B.vwm
variax-workbench podxt edit original.l6t A.l6t --name 'Version A' --set TEMPO 120
variax-workbench podxt edit original.l6t B.l6t --name 'Version B' --set TEMPO 132
```

Variax editor bank and slot indices start at zero. PODxt file positions use
one-based `BANK:TONE` values. Stored Variax recall uses a named bank and
one-based selector position.

### Open and copy Workbench HD files

```sh
variax-workbench workbench-hd open-preset model.whd
variax-workbench workbench-hd open-bank bank.bnk
variax-workbench workbench-hd open-bundle library.bun
variax-workbench workbench-hd save-preset-as model.whd copy.whd
variax-workbench workbench-hd save-bank-as bank.bnk copy.bnk
variax-workbench workbench-hd save-bundle-as library.bun copy.bun
variax-workbench workbench-hd edit library.bun --slot 0 1 --set BODY 5 float 0.25 --save-as edited.bun
```

The Open commands validate the selected container and list the preset names.
Save Preset As uses `--replace` to replace an eligible existing preset.
Save Bank As and Save Bundle As require a new destination.
Use `--cancel` in place of the Open path or the Save As output path to cancel.
On the desktop, each Open action starts a new tab. Save Bundle As suggests
the open bundle’s filename. Append `--save-as OUTPUT [--replace]` to `edit` to save the
retained edits from that invocation.

### Reload selected Variax items

For Variax Sync and Read unmodified, repeat `--slot BANK SLOT` and `--bank BANK`
to select model and bank-name rows independently. Indices start at zero.
This command reloads bank 2’s saved name and its model at slot 1 into a new file.

```sh
variax-workbench device read-unmodified variax draft.vwb restored.vwb --bank 2 --slot 2 1 --yes --confirm
```
 A write that includes
a bank-name row is refused while its separate switch is closed.

### Run Rig Check and read the report

```sh
variax-workbench rig-check practice practice-report.txt
variax-workbench rig-check report-show practice-report.txt
variax-workbench rig-check run
variax-workbench rig-check continue /path/to/original-real-report.txt
```

Practice uses simulated devices. Type `accept` at the start notice and use
the displayed choices to run, skip, review or stop. Real mode accesses the
rig only through the steps you authorize. Real writes also require earlier
checks to pass and the confirmation shown in the save notice. The terminal
prints the Real report path. Continue uses the original Real report and its
checkpoint and evidence. Use `rig-check report-copy REPORT NEW_FILE` to
export a review copy. These commands are interactive and use text output.

### Export session logs

```sh
variax-workbench diagnostics logs
variax-workbench diagnostics status --log /path/to/selected-session.jsonl
variax-workbench diagnostics export-log --log /path/to/selected-session.jsonl --output review.jsonl
```

Supply an explicit source and a new output path. Close a session before
exporting an in-use log from this CLI. A saved Device Check report can also
be copied with `diagnostics device-check-report FILE --output NEW_FILE`.
See the [session log guide](../session-log.md) for the log's format.

## Editor Help and preferences

`editor-help variax` and `editor-help podxt` print the topics available in the
desktop Help. Use `--topic "Tone Locker"` to select one.

Use `variax preferences` or `podxt preferences` to read General settings.
Both commands accept `--author`,
`--double-click-opens on|off`, `--home DIR` and
`--clear-optional-dialogs`. The active editor in an offline `session` also
supports `window editor`, `window librarian` and `window hide-librarian`.

## Sessions and scripts

Run `variax-workbench session` to read commands from stdin, or
`variax-workbench session set-list.txt` to read a UTF-8 script. Use `help`
inside a session. Write one command per line, quote paths that contain spaces,
and use `#` for comments. Relative paths are resolved from the working
directory. Shell substitutions and glob expansion do not run inside the
session. The following script saves a new library copy.

```text
open variax 'Show library.vwb'
variax edit --slot 0 0 --name 'Opening model'
close --save-as 'Show library A.vwb'
quit
```

A rejected line reports its line number and later lines still run. The
invocation reports failure if any line failed. Dirty EOF reports incomplete
work and attempts to preserve editor recovery copies. Use `close` or `quit`
with a save, confirmed discard or cancel decision as indicated in the session.
See the [editor session reference](../cli-coverage.md#offline-editor-sessions).
The [PODxt device edit session](../cli-coverage.md#live-edits) has its own
commands and flags for consent and applying drafts.

## Exit codes

| Code | Meaning |
| --- | --- |
| `0` | Operation completed, a successful inventory found zero units, or the stdout reader closed early. |
| `1` | Operation failed, for example unreadable input, invalid file data or checked release failure. A session also returns failure when lines were rejected and the session otherwise ended cleanly. |
| `2` | Command or argument usage error. |
| `3` | Operation refused, including declined or missing consent, a closed switch, or an unavailable route or build. |
| `4` | Operation incomplete, with partial or unverified results, an uncertain store, or unresolved draft work at EOF. |
| `130` | Explicit cancellation or an active stop handled by the operation. |

When a stdout write detects that a reader such as `head` or `grep -q`
closed the pipe early, the CLI exits quietly with code `0`. This applies to
text, JSON and JSON Lines. An active Follow, tuner or download stops and
attempts checked release before exiting. A checked release failure is
reported on stderr with code `1`.

In text mode, use stdout for the command's results and stderr for diagnostics.
Device reports can include errors in their stdout result. For automation,
check the process exit code even when the command created an output file.
For commands with `--json`, also check the envelope below.

## JSON output contract, schema 1

This contract applies to commands that advertise `--json` in help. A
non-streaming command emits one JSON object on stdout. Follow, tuner and editor downloads
emit JSON Lines, with one object per line and no surrounding array. Explicit help prints help text. Standalone report
files, session logs and `hd500x transform-record` have their own formats.

| Field | Type | Meaning |
| --- | --- | --- |
| `schema` | integer | `1` for this contract. |
| `status` | string | `ok`, `failed`, `refused`, `incomplete` or `cancelled`. Usage errors use `failed` with process exit code 2. |
| `error` | string or null | Human-readable explanation for non-`ok` outcomes. Its wording is for display. Scripts branch on `status` and the exit code. |

Object key order and whitespace can vary. JSON paths are display strings.
The sections below specify the payload keys at schema 1. A shape or
semantic change to an existing response requires a new schema version and
updated documentation and goldens. New commands can use schema 1 with their
own documented payload and golden fixture.

### Offline JSON payloads

These payloads appear on success. On refusal, cancellation or failure the
envelope has only the common fields.

| Command | Payload |
| --- | --- |
| `diagnostics repository` | `branch` and `commit` strings, `origin` string or null, `changed_files` integer. |
| `variax preferences` | `default_author` string, `artwork` and `body_definitions` path strings or null. |
| `podxt preferences` and `variax preferences --general` | `default_author` string, `double_click_opens_editor` boolean, `library_home` override path or null for the platform default, and the deprecated read-only `show_help_on_startup` boolean. The legacy boolean preserves the stored value (default true) for schema 1 readers. Help opens only on request, and the CLI no longer accepts `--startup-help`. |
| `variax factory-reference` | Zero-based integer `bank`, string `name`, `positions` array of label strings in bridge-to-neck order. |
| `variax panel` | String `panel` and `preset`, string or null `unavailable`, `models` array. Each model has integer `slot` and `id`, string `name`, boolean `enabled` and a `parameters` array. Each parameter has integer `id`, `bits` and `value_type`, string `value`, and string-or-null `label` and `unit`. |

### Device report payloads

Every non-streaming device JSON command adds `units`, an array that is empty
when no unit result is available. Each unit has strings `id`, `family`,
`model`, `route` and `state`, string-or-null `firmware` and an
`operations` array of strings. `detail` is an optional display string.
Unit `state` is one of `observed`, `bridge_candidate`, `verified`,
`staged`, `unverified`, `incomplete`, `cleanup_failed`,
`slot_state_unknown`, `cancelled`, `refused` or `sent`. A unit can retain evidence
even when the command ends unsuccessfully. Extra fields are omitted when
their evidence is unavailable.

| Command | Additional unit fields |
| --- | --- |
| `device list`, `device status` | Use the common unit fields. |
| `device read-current variax` | `settings` has string `scope` and `name`, and a `parameters` object whose keys identify controls and whose values are numbers or booleans. |
| `device read-current podxt` | `tone` has string `name`, `summary` array of strings and `controller_values` array of byte integers. |
| `device podxt-diagnostic` | `tone` uses the same fields as the PODxt current-tone read. For packs, `diagnostic` has `kind: "packs"`, integer `mask` and a `names` array of strings. For globals, `diagnostic` has `kind: "globals"` and `values`, an array of pairs `[name, value]` with a string name and an integer or null value. Null means no reply for the field. |
| `device backup` | `backup` has string `path`, boolean `complete` and integer `captured_entries`. |
| `device recall podxt` | `recall` has strings `channel`, `tone` and `linked_variax`. |
| `device recall variax` | `variax_recall` has `kind: "stored"`, string `bank` and integer `slot` starting at 1. |
| `device recall variax-linked` | `variax_recall` has `kind: "linked"` and strings `channel` and `model`. |
| `device stage podxt`, `device edit podxt` | `edit` has string `control` and `channel`, integer `before` and `requested`, integer or null `observed` and boolean `unsaved`. |
| `device store podxt`, `device store-current podxt` | String `stored_slot` when verified. |
| `device review-locker-channel podxt`, `device review-current-store podxt`, `device verify-current-store-backup podxt`, `device verify-whole-tone-backup podxt` | Review and verification text is in `detail`. |
| `device write-to-device variax`, `device sync variax`, `device read-unmodified variax`, `device revert variax` | `variax_sync` has `verified` and `pending` arrays of zero-based integer pairs `[bank, slot]`, boolean `store_unknown` and string or null `output`. When present, `reloaded_banks` and `sent_banks` contain zero-based bank indices, and `bank_store_unknown` flags an uncertain bank-name send. |

### Follow and tuner events

Each line emitted after a unit is selected has the common envelope,
a string `unit` ID and an `event` tag. If the command stops before it can
emit a unit event, it emits only the error envelope. A stream can finish
with `ended` or `error`. A deliberate stop yields `cancelled`. A
disconnect ends the stream with `incomplete`. Tuner pitch readings use
`pitch_status` to keep the reading distinct from the command outcome.

| Event | Fields in addition to `unit` and `event` |
| --- | --- |
| `preset` | String `bank` and integer `slot` starting at 1. |
| `volume`, `tone` | Integer `value`. |
| `tuning_override` | Boolean `enabled`. |
| `connected`, `disconnected`, `dsp_overload`, `midi_queue_overflow`, `clip`, `tap` | None. |
| `channel` | String `label`. |
| `controller` | Integers `number` and `value`. |
| `tuner_mode` | Boolean `active`. |
| `save`, `saved_tone` | Strings `bank` and `slot`. `saved_tone` also has a string `name`. |
| `current_tone` | String `name`. |
| `tuner` | String or null `note`, integer or null `cents`, string `pitch_status`. |
| `backup` | Startup library backup result with string `path`, Boolean `complete` and integer `captured_entries`. |
| `warning` | String `detail`. |
| `ended` | String `outcome` of `completed`, `stopped` or `disconnected`. |
| `error` | String `state` from the device state list and string `detail`. |

### Editor download progress

`device download` emits progress as JSON Lines. Each progress or result
record has a string `state` and integer counts `read` and `total`.
`detail` is an optional display string. A usage or file error detected
before progress starts emits only the common envelope.

| Record | `state` values |
| --- | --- |
| Progress | `discovering`, `waiting_for_rig`, `reading`, `retry_wait` and `partial`. |
| Terminal result | `complete`, `skipped`, `cancelled`, `refused`, `unavailable`, `unverified`, `incomplete`, `disconnected`, `cleanup_failed` and `save_failed`. |

Intermediate records use `status: "ok"`, including `partial` before the
terminal failure that explains why no document was published. Use the process
exit code and final envelope to determine the result. An explicit
`--skip` returns `ok` with state `skipped` and zero counts.
