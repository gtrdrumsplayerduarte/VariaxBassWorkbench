# Workbench session log

Passive USB presence records use the bounded reasons `line6_admitted`,
`line6_supported_pending_route`, `line6_known_unsupported`, `line6_ambiguous`,
and `line6_unknown`. These
contain no product names, serial numbers or attachment paths and do not mean
a device was opened or identified.

The first-launch backup offer uses the typed `workbench_hd_backup` auxiliary
action for Workbench HD selections and results. The `workbench-hd backup` CLI
records blocked worker admission until the verified native download route is
available ([#560](https://github.com/guirossibrum/VariaxWorkbench/issues/560)).

Workbench writes a local JSON Lines log for each desktop session under `Documents/Rig Check/log/`. Each line carries the schema version, Unix timestamp in milliseconds, application version, build, revision, severity, platform, endpoint and event category. Every line also carries an opaque session ID. Related events share a process-local operation ID. A distinct child phase names its immediate parent operation. When a connection outcome has typed causal evidence from a different operation, it names that operation separately. A Variax reuse outcome can reference a completed live fetch only within the same log session. Package builds use the pinned source revision. Local builds record the Git checkout's commit when available.

## Format and locations

The offline editor command `variax-workbench session` uses the same local
sink and compiled log level. Shell and family actions share a session
operation, with child operations for commands and affected tabs. The log
records typed actions and outcomes. Script text, paths, edited preset
values and recovery files stay outside the log.

Workbench uses `Documents/Rig Check/log/` on Linux, macOS and Windows.
On Unix, an absolute `XDG_DOCUMENTS_DIR` selects the Documents folder.
Rig Check writes its session logs to `log/rig-check/`. Preferences, first-launch
backup choices and caches remain in the OS application data folder.
Existing logs stay in their previous folders. `diagnostics logs` lists
Workbench sessions from both the current and previous folders. Use
`--data-dir` to list logs from a specific older data folder.

The first part is `workbench-session-<20-digit Unix milliseconds>-<unique suffix>.jsonl`. Later parts append `-part-000002`, `-part-000003`, and so on before `.jsonl`. Every part carries the same session ID and starts on a new record. If Workbench cannot resolve or write the folder, logging is unavailable and Workbench can continue.

## Export and diagnostics

In Workbench, open **Help → Diagnostics** to see the first part of the current session, log folder, active minimum level and sink status. **Open log folder** opens the folder in the system file manager. **Export session log…** opens a save picker in `Documents/Rig Check/log/export/` and copies all current parts into one JSONL file in order while Workbench stays open. Choose a new file name if one already exists. The panel shows canceled, completed and failed exports. Rig Check reports and exports have their own locations.

## Levels

Development and local owner builds record TRACE, DEBUG, INFO, WARN, ERROR and CRITICAL, including optimized owner builds. The public package profile (`VARIAX_LOG_PROFILE=v1`) records ERROR and CRITICAL, plus an INFO recovery record linked to an ERROR accepted by the same log session. Local owner delivery selects TRACE on Linux and macOS USB and on Windows GNU offline. A combined delivery that reuses a hosted Windows distribution package inherits that package's ERROR level. The compiled marker retains its v1 format, and `--log-default-level` prints the effective minimum.

## Queue and part limits

TRACE sessions use an unbounded in-memory queue, so a burst does not block the UI or drop admitted records. Other levels retain the bounded queue of 1,024 messages, with 768 slots available to TRACE and DEBUG and the rest reserved for higher-severity records and control requests. Connection retry scheduling and verification wait, successful Variax preflight, sweep and preset return, Variax identity sends, and successful checked release use INFO. For bounded queues the worker writes an ERROR `queue_overflow` record with the total `dropped` and the counts in `dropped_by_severity` when the queue fills.

Owner, development and test builds use a 16 MiB limit per part. Public builds
use 4 MiB per part and keep the ERROR default. The last 64 KiB of each part
are reserved for WARN and above. When a record would exceed its budget, the
writer records an ERROR `size_limit` event using space reserved for that
marker. It reports the count and bytes dropped (zero when the triggering
record continues in the next part) and names that next part number. Queue
overflow still produces a separate ERROR record with per-severity counts.

## Retention and privacy

Retention counts complete sessions. Workbench keeps the current session and
the most recent previous session, including all continuation parts, and
protects all parts of an active session with the first part's lock. More than
two concurrent writers can temporarily exceed the history count. Copy an owner
test log before starting the app a second time after the test. The writer
releases that lock explicitly when it finishes. `diagnostics logs` lists one
path per session. Select any retained part with `diagnostics status --log` or
`diagnostics export-log --log` to inspect or export the whole closed session.
Use the desktop picker for an active session. Export copies every part in
order to one non-overwriting JSONL file, which can exceed the per-part limit.

Records contain typed facts such as device family, action, disposition, duration and bounded control comparisons. The schema excludes free-form device errors, paths, preset names, serial numbers and raw preset or transport data. Workbench does not upload logs.

## Connection events

Automatic inventory scans, attachment decisions, identity workers, and startup library attempts descend from a launch operation. A recoverable silent or incomplete identity result withdraws verification. VDI notices and upstream USB inventory changes provide separate detach evidence. The shell records the next startup sweep attempt and its delay after the existing checked result allows a retry. A Follow miss can parent the next verification attempt. Open editor carries the same operation as its UI event and reports whether progress was dismissed or stayed available in the background.

Automatic inventory scans record the first successful result and later changes to the detected device keys or support states. Unchanged results are summarized about every 60 seconds in `inventory_summary`, with the scan count, elapsed time and maximum request duration (including any time queued). Confirmed scans, scan errors and stale requests retain their individual records. The summary contains no device payloads or identifying paths.

A failed startup download keeps its ERROR at the time it is shown. A user retry logs its link to the failed operation; if the retry succeeds, a `recovered` record carries `recovers` with that operation ID. The public log includes that INFO recovery only when it accepted the referenced ERROR. Automatic retries remain WARN and use `caused_by` to identify the interrupted attempt. Other producers do not yet share the startup download retry lifecycle (#387).

See the [transport inventory](reference/session-log-inventory.md#lane-1-detection-and-shared-transport-audit-333) for route and release details.

Session sends, poll results and reply waits carry route class, request kind
and exchange sequence when available. Outside bulk reads, each received packet
produces a poll record. Its reply kind can be `Multiple` when the packet
completes several frames. Scoped waits also carry stage, outcome and duration. Passive
listening suppresses empty polls outside an active request. Repeated identical
poll and interrupt-rearm outcomes become one summary record with a `repeated`
count and summed `total_duration_ms`; summaries flush before other transport
records and at the end of the operation. Sends, replies, timeouts and failures
stay individual records (#513). Opens and checked
release have separate outcomes. Variax protocol phases add bounded family
operation, reply, reason, retry, ordinal, slot and sweep counts.

Bulk PODxt library reads and Variax library sweeps write a start and finish
record with request and reply counts by kind, received byte count, elapsed
time and the slowest reply wait. Routine read details stay in a 50-record
in-memory ring; a timeout, gap, retry, unexpected reply or failure flushes
recent details to the log. State-changing sends and unrelated user actions
remain individual records. Packet contents are never included.

The held Variax presence check is an exception: unchanged successful checks
produce a `presence_summary` about every 60 seconds, with the route, count,
elapsed time and maximum check duration. The first verified state is logged;
silence, the same-open resend, cancellation and failure retain their detailed
transport and timed-check records. These records contain no device payloads
([#565](https://github.com/guirossibrum/VariaxWorkbench/issues/565), [#598](https://github.com/guirossibrum/VariaxWorkbench/issues/598)).

## Window events

Workbench and Rig Check record root-window transitions at INFO. Each `window`
record carries `unix_ms`, the app endpoint, an `event` and its `source`.
The viewport source reports `focused` and `unfocused` and records
`minimized` and `restored` when the viewport reports them.

On native Wayland under Hyprland, a worker uses local compositor events and
snapshots to report whether the app's own window is on a displayed workspace.
The `hyprland` source records `hidden` and `shown`, and labels taskbar
minimize and restore requests `minimize_requested` and `restore_requested`.
The Wayland viewport exposes focus even when compositor visibility data is
unavailable. Window records contain no titles, PIDs, native window addresses,
workspace IDs, monitor names or raw compositor messages.
[Hyprland IPC](https://wiki.hypr.land/ipc/)

Synthetic Workbench HD uploads record `send_hd_edit`, `store_hd_slot`,
`upload_hd_all`, and `cancel_hd_upload` as typed editor intents; those events
omit preset data and paths. Native sends remain unavailable (#533).

Workbench HD records `open_wb2_preset`, `open_wb2_bank`, `open_wb2_bundle`,
`save_wb2_preset_as`, `save_wb2_bank_as`, and `save_wb2_bundle_as` as shell
commands. Picker admission and completion share an operation ID. File errors
also emit an ERROR `operation_finished` event. These events omit file paths
and preset names.

## Coverage matrix

| Surface and records | Diagnosis available | Evidence still needed |
| --- | --- | --- |
| Shell and shared controls `ui` | Typed command, input and outcome. Operation and parent IDs correlate a click with dispatch, confirmation and affected tabs. | A background state can change without a click. The rendered connection card now has its own record. Other rendered surfaces have their existing action and result evidence. |
| Workbench HD factory preview `ui`, `operation_finished` | `load_wb2_factory` records whether the local bundle loaded, was absent, or could not be opened or parsed. Failed operations are visible at ERROR. | The desktop and CLI show file errors. Paths and preset names stay out of the session log. |
| Workbench HD Device Info `ui` | `open_wb2_device_info`, `close_wb2_device_info`, and `rescan_wb2_device_info` record dialog actions. Rescan uses the shared detection workflow. | No device name, serial number, or firmware value is logged. |
| Workbench HD quit files `ui`, `operation_finished` | `save_wb2_quit_files` or `decline_wb2_quit_files` records the decision and aggregate save disposition. | The desktop and CLI show each result. Paths and source contents stay out of the log. |
| Connection cards `connection_card` | The status branch actually painted for a logical card and generation, optional upstream card, and counts for visible sync progress. The same status produces one record across repaints. An update replaced before rendering produces zero records. | The shell can bind the read operation with `Connections::observe_sync_status`. Before binding, the card uses its own Workbench operation. Detail strings stay private. The sync attempt supplies the typed cause. [#384](https://github.com/guirossibrum/VariaxWorkbench/issues/384) |
| Discovery and scheduling `connection`, `route_use`, `timed_check` | Production records identify route class, verification, retry delay and publication, contention and known holder, wait duration, timed-check purpose, interruption cause, and a verified recovery's earlier attempt. | Continue validating correlated startup scenarios and native evidence. [#384](https://github.com/guirossibrum/VariaxWorkbench/issues/384) |
| PODxt save notices `podxt_save_notification`, `podxt_save_selection`, `podxt_recall_baseline` | A complete decoded notification produces TRACE `arrived` and `completed` under one operation; `discarded` means the listener window was no longer current. The typed boundary `observer_bookkeeping` is the ingress update, not physical store completion. Notice operations carry an attachment observer as parent; the selection's `observer_operation` links that observer to the selection operation, whose existing recall echoes and new baseline record share its operation ID. Selection coverage is `active`, `unavailable`, or `busy` when a nonblocking sample could not obtain the observer state. `history_reset` distinguishes a fetched tone from a cached selection. | A partial frame has no decoded save notice. Missing or dropped TRACE records cannot prove that no save occurred. No tone contents or names are recorded. [#555](https://github.com/guirossibrum/VariaxWorkbench/issues/555) |
| PODxt receiver gap `podxt_save_gap` | TRACE `started` and terminal `ended` or `attachment_invalidated` records share the cause `foreground_yield` or `listener_stopped`. A verified reopen ends the gap; attachment invalidation terminates it without asserting a reopen. Later decoded notices retain their usual records. | A save occurring in a gap may be missed. [#447](https://github.com/guirossibrum/VariaxWorkbench/issues/447) |
| PODxt startup identity `podxt_early_identity` | INFO records the reported family, member, major and minor for a matching PODxt Live identity below 3.00. | This does not identify the component that replied or establish its boot timing. [#590](https://github.com/guirossibrum/VariaxWorkbench/issues/590) |
| Shared protocol and native routes `transport`, `checked_release` | Closed request, reply, route and native boundary types, sequence, outcome, and duration where available. Orphan-quiet now explicitly identifies an unattributed fragment and retains the active wait's request context when known. Checked release and quarantine retain terminal evidence. | A lone tail cannot establish the sender or prior request. Correlate a prior operation only where the receive owner can prove it. The route class alone cannot identify concurrent holders. |
| Variax editor and family `ui`, `connection`, `transport.variax` | Typed editor actions and exchange reasons, including identity, span retries, sweep, read-back, preset return, Follow and protocol cleanup. Acquisition and reuse are correlated to checked results. | Some family failures have a low-level reason but no typed user-facing terminal outcome. Preserve the family reason and add the scheduling decision on the attempt. |
| Workbench HD protocol `transport` | Fake-link identity exchanges use `Identity`, `WorkbenchHdSessionOn`, and `WorkbenchHdModelQuery`. Slot selection uses `ProgramChange`. | Structured observations carry request kinds and transport outcomes. |
| PODxt `convert-to-live` CLI `ui`, `operation_finished` | `convert_tone_to_live` records the conversion request and disposition. The operation result omits paths and tone metadata. |
| PODxt file browser sort `ui`, `operation_finished` | `sort_locker_files` records the sort action and result without filenames or paths. |
| PODxt file browser management `ui`, `operation_finished` | `new_locker_folder`, `rename_locker_path`, and `delete_locker_path` record the operation and result without names or paths. |
| PODxt multi-folder deletion `ui` | `confirm_locker_folder`, `confirm_all_locker_folders`, `skip_locker_folder`, `skip_all_locker_folders`, and `cancel_locker_delete` record the folder decision without names or paths. |
| Offline PODxt Pro FX Loop `ui` | `fx_loop_enable` records the old and requested Boolean and the disposition for the editor and file CLI. Desktop and Live CLI refusals use `blocked`. |
| PODxt editor and family `ui`, `podxt_sync`, `podxt_store`, `transport.podxt`, `operation_finished` | Typed recall intent and target, cached or addressed evidence, draft retention, verification, store outcome, and checked release. Normal selection records the one-shot send and optional echoes. | Historical drain, settle and verification waits do not occur on the normal selection path; separate checked procedures retain their own observations. Native acceptance remains pending. [#386](https://github.com/guirossibrum/VariaxWorkbench/issues/386) |
| Workbench HD editor `ui` | Endpoint `workbench_hd` records `select_preset`, `select_all`, `copy_presets`, `paste_presets`, `set_parameter`, `undo`, `redo`, and `revert_to_original`. Selection and paste locations use zero-based bank and slot indices. Clipboard events include the copied count. Parameter edits include the validated group and index. | Applied and no-op actions use TRACE. Failed actions use WARN. Preset names, values, file names and paths stay private. |
| Workbench HD action simulations and transfer requests `ui` | `view_pickups`, `view_strings`, `open_string_levels`, `open_alt_tunings`, `close_hd_dialog`, `hd_string_level`, `store_hd_string_levels`, `cancel_hd_string_levels`, `download_hd_library`, `cancel_hd_download`, `send_hd_edit`, `store_hd_slot`, `upload_hd_all`, `cancel_hd_upload`, `select_hd_guitar_tuning`, `select_hd_user_tuning`, `copy_hd_tuning_to_user`, `rename_hd_user_tuning`, `begin_hd_user_tuning_rename`, `cancel_hd_user_tuning_rename`, `delete_hd_user_tunings`, `close_hd_tuning_simulation`, `start_hd_pitch_simulation`, `hd_pitch_octave`, `hd_pitch_cents`, `hd_pitch_mix`, `hd_pitch_cents_lock`, `hd_pitch_mix_lock`, and `hd_pitch_preset`. | CLI simulation records the same typed intent as the GUI; indices and counts are numeric, while names and parameter values are omitted. Send and store events record requests only; live routes remain unavailable pending verification. |
| HD500X and Recording `ui`, operation outcomes | Closed offline editor and file actions, and recording-control intent. Each surface exposes its available actions through the shared inventory. | HD500X live device support and recording streams lack production workflows. Offline result flags describe local behavior. |
| Device Check `ui`, `device_check_stage`, `device_check_aux`, `transport` | Consent, stage and worker admission, picker disposition, results and scoped device exchanges. | A stopped stage alone can conflate refusal and failure. The deeper producer records carry reasons where available. |
| Rig Check `rig_check`, `transport` | Launch mode, catalogue ID, stage and decision, typed stop or failure classification, recovery, cleanup, and report actions. | The private report carries exact answers and display details. Standalone owner probes use private capture formats. |
| Session lifecycle `session_started`, `session_finished`, `queue_overflow`, `size_limit`, `gui_startup_failed` | Log availability and termination evidence, queue drops by level, part rotation, and startup failure. | Queue drops limit reconstruction. Part numbers and the session ID locate the continuation. [Log retention and privacy](#retention-and-privacy) |

See the [producer and action inventory](reference/session-log-inventory.md) for feature details, offline coverage and package verification.

## Severity policy

| Level | Producer decision |
| --- | --- |
| TRACE | An individual UI gesture, routine transport exchange, or detailed protocol fact. |
| DEBUG | A normal internal decision, expected cancellation, or a fine-grained state change such as a visible progress count. |
| INFO | A meaningful milestone, operator decision, visible card transition, ownership handoff, retry schedule, or verified recovery. |
| WARN | An abnormal attempt or degraded observation that leaves room for retry, checked cleanup, or recovery. This includes timeouts, transport primitives returning failure, and scheduler interruptions. |
| ERROR | A user-affecting operation has ended unsuccessfully or an explicit stop leaves device or recovery state unverified. Diagnostic log loss also uses ERROR so public logs report missing evidence. |
| CRITICAL | A fatal application problem prevents the session from operating, such as GUI startup failure. |

The workflow owner emits a terminal failure with a closed reason after its
existing retry, handoff and cleanup decisions. An interrupted attempt records
its reason and the causal operation when known. Its verified recovery uses a
new or resumed operation and a `caused_by` link to the interrupted attempt
in the same session. A verified result for some other request proves only
that request succeeded. For paired startup, readiness and waiting are
separate from user-affecting failure. [#384](https://github.com/guirossibrum/VariaxWorkbench/issues/384)
owns the ordering and suppression of premature failure on the card.

Keep the owner TRACE and public ERROR thresholds. Record only enums, numeric
counts, elapsed times and process-local references approved by the schema.
Names, paths, serials, hardware addresses, raw packets, and free-form
display or error strings stay outside the log.

See the [integration points](reference/session-log-inventory.md#integration-points) for #384 and #386.


### Spider V identity

Standalone Rig Check steps 9.1–9.6 record a bounded `spider_identity` event with
the outcome and a checked-release flag. The [step number](rig-check/catalogue.md#standalone-spider-v-identity-checks) identifies the member. Transport observations use
`linux_spider_v30_raw_midi` for the V30 and `linux_spider_v_raw_midi` for the other members. The log omits the firmware text,
serial number and reply bytes. [#628](https://github.com/guirossibrum/VariaxWorkbench/issues/628)
