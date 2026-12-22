# Session log producer and action inventory

## Coverage

The [coverage matrix](../session-log.md#coverage-matrix) and [severity policy](../session-log.md#severity-policy)
describe how to read the records. The test suites define offline coverage.

| Area | Recorded now | Coverage pending |
| --- | --- | --- |
| Buttons | The HD500X, PODxt, Workbench, Device Check and Rig Check decision inventories below | Other family editor controls |
| Switches | Shared tuning Enable and Lock and pickup enable, HD500X effect enable offline and individually identified PODxt Live, staged and file stage switches | Other switches and toggles in the family editors and tools |
| Dials and sliders | Shared tuning fields and neck slider, pickup position and angle, tuner display choice, HD500X slot, index and parameter sliders and individually identified PODxt Live, staged and file stage dials and choices. Live batches correlate queued values, coalescing, dispatch and checked outcomes | Other editor dials and sliders |
| Device | Device Check consent and stage lifecycle, backup and tone consent, picker, workers and checked release, Variax step 3, and Workbench's automatic Linux/macOS detection and startup operations. Shared Session and checked native transport boundaries supply bounded exchange and cleanup events where the caller installs a trace | Individual USB transfers, optional WinMM candidate diagnostics, native hardware verification. Rig Check coverage is listed below |
| PODxt editor and family | Checked and covered-cache recall, current-tone reads, Live entry, Follow, staged Apply and Undo, draft replay, tuner, tone bank and full library, diagnostics reads, and Store. Editor operations correlate typed exchanges and the available route or checked release evidence | Native hardware verification and packaged acceptance |

PODxt recall records zero-based Program Change indices. The addressed path records saved-slot evidence from the checked link. A mismatch can include a name-change flag, bounded CC numbers and values with their classification, and opaque offsets with XOR masks. The editor records device-buffer draft provenance after checked release and before attempting continuation. On a retained Linux or macOS receiver, a covered clean selection records `sent` with `retained_route` and `cached_slot` evidence after one Program Change. TRACE labels the `send` phase and any matching `program_echo` and subsequent `controller_echo` observed by the passive receiver. Once sent, the app displays the covered copy without waiting for an echo. If the cache is ineligible, the checked addressed route supplies its own read and release evidence. Preset names and draft bytes stay in the editor. Live control values use the existing PODxt encoding and report the verified value after release. Repeated input for an identical pending value adds no queue event.

### Shared widget action inventory

Shared widget events use TRACE, `category: "ui"`, `control: "shared_widget"` and
`action.kind: "shared_widget"`. The action carries the fixed `id`, the
`gesture` and `input` from the acted-on widget. A pointer hit or captured drag
identifies pointer input. A focused activation, an unambiguous numeric commit,
or a consumed tuner navigation key identifies keyboard input. Ambiguous
focus-loss commits use `other`. Strings use the editor's low-to-high index
(`one` is index 0). Pickups are `first` and `second`.

| Surface | Action IDs | Old and new values |
| --- | --- | --- |
| Alternate-tuning buttons | `tuning_presets`, `tuning_reset`, `tuning_flatten`, `tuning_sharpen` | Command only |
| Alternate-tuning switches | `tuning_enable`, `tuning_mix_lock` | Booleans |
| Alternate-tuning input | `tuning_shift_field`, `tuning_shift_lane`, `tuning_mix`, `tuning_detune` | A string plus semitones (−12 to 12), mix (0 to 1), or cents (−100 to 100) |
| Body and pickup selection | `body_select`, `pickup_select` | Command and pickup when applicable |
| Pickup enable and position | `pickup_enable`, `pickup_position`, `pickup_angle` | A pickup plus a boolean, inches (0.1 to 9.5), or degrees (−45 to 45) |
| Tuner view | `tuner_view` | `digital` or `analog` |

Tuning and body records describe accepted widget proposals. The family editor
still applies its own edit and device admission rules. During a drag, each
distinct proposal compares to the preceding one. An out-of-domain stored
numeric value is serialized as null when the user proposes a valid replacement.
A tuner choice is applied to the running view. Its record is failed if saving
the view preference fails. Repaints, disabled controls, unchanged proposals,
focus navigation without a value change, abandoned or invalid numeric entry,
and drag bookkeeping add no records.

For family-owned actions, `ui::interaction::button_input` classifies an
activated response and `Switch::show`, `Selector::show`, `Knob::show`, and
`ui::interaction::slider` expose old/new values and provenance. The selector
reports the chosen item's input and finite option index. The chain block reports
the LED's switch separately from its artwork response, and the shared dialog
returns provenance for the selected button or dismissal. These seams return
interaction data to the owner without creating a second log event. Shell-owned
connection intents and editor-owned tuner Stop/Dismiss keep their command
records. Connection retries, device stages and checked operation outcomes
continue to use their own lifecycle records.

### HD500X offline editor action inventory

HD500X actions use TRACE and endpoint `hd500x`, with the `hd500x_editor`
control and action kind. Input identifies the acting pointer or keyboard
widget. `other` covers ambiguous focus loss and calls delegated by the shell.
File records use one operation ID from request through picker response and,
when a path was selected, the file operation's completion. The shared shell
records toolbar and shortcut provenance for Open, Save and Save As. Both
shell save routes ask the HD500X editor to save a new copy.

| Surface | Recorded actions and values |
| --- | --- |
| Files and close | Open HD Edit file, Save copy, Save copy and continue closing, Keep editing and Discard unsaved. Picker cancellation, copy collision, read/write failure and success have typed dispositions. A delegated save without a selected file is blocked. |
| Library | Select a session-local entry by ordinal, change the bundle setlist (0–7) and preset index (0–63), and extract a child as a separate library entry. |
| Effect and model | Adjust FX slot (0–7), enable or disable its effect, expand or collapse reverb defaults, open target menus, and select and apply the admitted distortion, dynamics, reverb and fixed replacement models. Model IDs come from the admitted catalog. |
| Parameters | Open and select recovered type-1, mapped type-1 and numeric controls by catalog index. Log staged percentage (0–100) or the integer within that parameter's editor bounds, and record the result of Apply separately. |
| Staged menus | Open the type-8, 9, 10, 11, 12, 13 and 19 menus and stage an admitted option by ordinal. Record Apply, Discard and Keep editing on the editor or close-dialog surface, with the FX slot and admitted model and key. Unknown imported values use null. |

A repeated selection or successful Apply that leaves the edited file unchanged
is a no-op. Activations carry one disposition. A slider drag uses one operation
ID for its distinct value changes. Idle frames, disabled options, unchanged
slider values, and automatic resets on a context change add no control events.
The action payloads omit file and preset names, paths, text, and opaque bytes.

Headless Workbench frames check pointer and keyboard input, drag correlation,
disabled options, close decisions, picker outcomes, and identical saved bytes
at TRACE and WARN with zero fake device calls. The HD500X editor has no device
route. Native picker and package acceptance remain part of #320.

### Lane 2 audit of shared UI and HD500X (#333)

Reviewed the production handlers for pointer activation and drag, keyboard
navigation and commits, selection, dialogs, and picker results. The action IDs
above are closed values. Widget labels, preset and file names, paths, serials,
raw file or device data, and error text stay outside these records.

| Surface and input | Record and disposition |
| --- | --- |
| Alternate tuning Enable, Presets, Lock, Reset, Flatten and Sharpen via pointer or focused activation | `tuning_enable` and `tuning_mix_lock` carry old/new booleans. The other four record command activation. All are accepted widget proposals. |
| Tuning shift, mix and detune via numeric entry, step or drag, and the neck's pitch lanes via pointer | `tuning_shift_field`, `tuning_shift_lane`, `tuning_mix` and `tuning_detune` carry string and bounded old/new values. Enter commits a valid edit. Escape abandons numeric entry. Tab and Shift+Tab move focus. |
| Body click, pickup click and double-click, pickup move and rotate including fine drag | `body_select`, `pickup_select`, `pickup_enable`, `pickup_position` and `pickup_angle` describe accepted commands or bounded proposals. |
| Tuner Digital/Analog, Space or Enter on the focused option, Left/Right selection, Tab/Shift+Tab, Escape and title Close | Only a mode change emits `tuner_view` with old/new mode and applied or preference-write failure. Stop returns to the PODxt worker's `stop_tuner` cancellation record. Terminal Dismiss returns to the editor's `dismiss_tuner` acceptance record. |
| Generic Switch, Selector, Knob, slider, chain, toolbar, tab and dialog chrome, including drag, numeric entry, focused activation and Escape | Values, response provenance and dialog decisions return to the family or shell producer. Connection rows and buttons likewise return shell intents. |
| HD Edit file Open, Save copy, Save copy and continue, picker accept/cancel, blocked save, and read/write outcome | `hd500x_editor` file command, picker decision and completion on one operation. Accepted reads and writes also emit `operation_finished`; a write failure remains visible with the WARN filter. Shell Open routes by content. Shell Save and Save As record shortcut or toolbar intent and delegate the same HD copy path. |
| HD library selection, FX slot, effect enable, setlist and preset selectors, and child extraction | `library_entry`, `effect_slot`, `effect_enabled`, `setlist_index`, `preset_index` and `extract_preset` record bounded index/value or result. A drag correlates its changes. Reselection that resets controls is applied. |
| HD reverb options panel, model target menus, fixed default replacement buttons and Apply for admitted distortion/dynamics/reverb defaults | `reverb_defaults_panel` and `default_model` record explicit panel/menu activation, model IDs and the replacement result. Passive popup dismissal is presentation only. |
| HD recovered type-1, mapped and numeric selectors, sliders and Apply | `type1_selector`, `mapped_selector`, `numeric_selector` and `parameter` record catalog indices and bounded old/new values. Apply records the mutation result independently of slider staging. |
| HD type-8/9/10/11/12/13/19 options, editor Apply/Discard, close-dialog Apply/Discard/Keep editing and dirty-file Discard/Keep editing | `choice` records the menu activation, staged ordinal, model/key/slot, old/new values, surface and result. Dirty-file choices use `discard_unsaved` and `keep_editing`. Save and continue uses `save_and_close`. |

The gallery is a standalone development binary with no session-log startup.
Its Outline, twelve-string preview, artwork and demonstration choices are
outside packaged Workbench acceptance. Disabled controls and focus-only or
repaint motion have no action records. HD500X has file operations only. Its
frames assert zero fake device calls.

Remaining work under #320:

- Lane 3: supply the Variax pickup scene's logical slot mapping and verify the
  family apply outcome for the neck's release-frame proposal. The shared widget
  mapping and release-frame sample are covered above (#338).
- Lane 4: add originating input to PODxt Stop/Dismiss owner records for
  Escape and title Close.
- Gatekeeper: verify native picker and log-profile acceptance in the packages.

### Workbench shell action inventory

Shell events use TRACE, `category: "ui"`, `control: "shell_command"`, and an action object with `kind: "shell_command"`, a fixed `id` from the table, and `input` of `button`, `shortcut`, `window`, or `dialog`. Button means activation of a rendered control, including keyboard activation through egui. Shortcut means a recognized shell keyboard command. Window identifies a close control or a native close request. Dialog identifies a modal dismissal or a close cancellation returned by the editor. Single-family actions use the typed endpoint where known. General and multi-editor commands use `workbench`.

| Surface | Action IDs |
| --- | --- |
| File toolbar and shortcuts | `open_in_editor`, `open_file` (Open in new tab or shortcut routing to the global picker), `save`, `save_as`, `save_copy`, `undo`, `redo` |
| Shell navigation and close | `home`, `select_tab`, `close_tab`, `quit`, `cancel_close` (the editor close prompt returns cancellation) |
| Offline entry | `open_file` (Home), `offline_menu`, `new_offline_tab` (menu or Home card), `edit_offline`, `open_offline_editor` (connection screen) |
| Home and connection rows | `open_connected_editor` (Home or startup), `open_connected_editors`, `allow_download`, `skip_download`, `retry_download` |
| Detection and progress | `detect_devices`, `confirm_detection`, `retry_guitar`, `confirm_guitar_recovery`, `cancel_editor_read`, `show_sync_progress`, `hide_sync_progress`, `close_sync_progress` |
| Help and tools | `help`, `diagnostics`, `open_log_folder`, `export_session_log`, `tools_menu`, `open_device_check`, `open_recording` |

Accepted means the shell routed or admitted the command. Applied means it observed the local change, such as opening a tab or changing progress visibility. Blocked means the shell recognized the action but existing admission rules prevented it. Queued, cancelled and failed capture the observed admission, cancellation or local failure. Shell-owned picker completions reuse the invoking operation ID and input. A selected path for a delegated action counts as accepted at the picker boundary. Editor save and async export results have their own handling. For global file open, the shell records whether it opened a tab or encountered an error. The family receives the originating Open, Save or Save As operation and carries it through file admission and picker completion. A tab picker uses its original editor while that editor is available. If the editor disappears, the family records cancellation and the native picker keeps the slot until it closes.

No widget labels, document names, tab or attachment identifiers, paths, free-form errors, input text or key codes are serialized. Automatic discovery uses connection events. Automatic entrance to Workbench, timed dismissal and repainting produce no shell command events. Disabled widgets that suppress activation produce no records. Other family modal choices and additional native transport outcomes remain pending.

### Normal Device Check action inventory

The shell's Tools menu records `open_device_check`. Within the Device Check window, TRACE UI events use `control: "device_check"` and an action with `kind: "device_check"`. The stage IDs are `usb_recognition`, `identification`, `settings_read` and `change_check`. Only an activated control that reaches dispatch can record intent.

| Action ID | Recorded outcomes |
| --- | --- |
| `consent` | Yes is queued when the stage is dispatched, or failed if the worker cannot start. No is cancelled. The record includes the step and choice. |
| `close` | Applied when the window closes immediately, with the pending consent stage if there is one. Queued when the running step must finish before closing. |
| `restart` | Applied when Device Check resets, blocked when a report is required first, and queued when step 1 is running. The record includes the pending or running stage when present. |
| `copy_report` | Applied when the detailed report is sent to the clipboard. |
| `save_report` | Queued on picker admission, then applied on successful save, failed on save error, or cancelled on picker dismissal or if closing Device Check discards its pending result. The `restart` flag identifies the combined save-and-restart choice. |

A dispatched stage records `category: "device_check_stage"`, a TRACE `started` phase and one `completed` phase after the worker returns and the existing checked cleanup finishes. Completion carries the bounded stage status, with passed at INFO and stopped at WARN. Consent, the lifecycle pair and any running-window close or restart share an operation ID. The completion describes the original stage even when the window closes or resets immediately afterward. Save picker admission and its outcome share a separate operation ID. Closing the window withdraws pending consent, and quitting during a stage uses the shell's Quit action and preserves any stage completion.

The records omit stage detail strings, report text, paths, device identity, settings and transport payloads. Repaints, disabled widgets and rejected repeat input create no events. Headless frames exercise separate stage Yes and No choices, held-worker close and restart, and report picker success, failure, cancellation and discard. Fake backends verify zero added device requests. Rig Check and other native transport remain separate coverage.

### Device Check backups and tone actions

The `device_check_aux` category identifies Variax backup, Variax full backup,
PODxt backup, Try current tone, and Play saved tone. Consent and folder picker
admission, selection, cancellation, and discard share one operation ID.
The worker uses a child operation. Its start, observed logical exchanges,
checked interface or descriptor release, and completion share the child ID.
When an open fails before acquiring a link, no release is reported. Paths,
typed-in channel labels, backup metadata, and device or release error text stay
outside the session log.

## PODxt normal editor action inventory

PODxt UI command records use `control: "podxt_command"` and a closed `podxt_action` identifier. The Live sidebar recall retains its `podxt_channel` identifier and separate channel evidence. Button records describe invocation, including picker admission and cancellation where applicable. Applied and failed records describe the observed outcome. File and Locker open carry the action through parsing and a subsequent unsaved-edits prompt. Exports and local backup verification carry the picker operation through the local result. Widget labels, filenames, tone names, metadata and confirmation text remain outside the log.

| Surface | Covered commands |
| --- | --- |
| File actions | Open menu, show file editor, open a tone file in the PODxt tab, import library backup, create tone/bundle/collection, export file tone list, save copy, request/confirm/cancel revert, Undo and Redo |
| File stage and document prompts | Save copy and open, discard and open, cancel open, apply name and metadata, open a playing tone as a file copy, return to playing tone, browse or explicitly open a sidebar channel copy, select file bank/tone, open Manage entry, duplicate/remove/move entry, select stage block, reset EQ, open Model packs, tap tempo |
| PODxt close prompts | Keep editing, discard staged Locker changes or tone edits, discard retained drafts, save/discard tone or bank, apply/discard pending AMP choice or EQ reset |
| Live stage | Edit, Live, Read playing tone, view staged tone, apply/discard staged edits, request/cancel live Undo, recall and confirm/cancel channel switch, review/close Store, verify Store backup, confirm/cancel Store, open/stop/dismiss tuner |
| Automatic and diagnostic operations | Startup tone, automatic tone-bank refresh, physical and passive Follow, session draft replay, edit-lock retry, diagnostic tone/packs/globals reads, read cancellation, recover/end edit session, verify whole-tone backup and resend |
| Tone Locker files and backups | Open/close Locker, choose folder, select/open/copy file tone, save clipboard, select backup slot, open backup copy, drop a device tone to save a new file |
| Tone Locker device and Sync | Read/cancel library, save backup, stage bundle, export list, select device slot, open/copy device tone, stage clipboard or editor tone, review/dismiss channel preview, stage rename, queue all or selected slots, revert selected or all, stage a dropped tone, choose backup, prepare/confirm slot, cancel Sync or pending Store |
| Original Store | Select destination bank and slot, verify original backup, confirm Store, cancel before dispatch |

Live value events keep `control: "podxt_control"` and carry a `podxt_control` object with the logical `id`, the main MIDI controller number `cc` and `low_cc` for split values. The IDs come from the typed PODxt control inventory. The action records encoded old/new dial or choice values, or logical on/off for switches, including the inverted amp enable. For example, Drive is `drive` on CC 13 and Tempo uses CC 89/90. The fields describe control values and do not include message bytes.

Staged and file value events use the same control IDs where the editor and Live share a control. The action kind is `podxt_edit`. It identifies the file or staged scope and records the switch, dial, choice or Tap gesture. The acted-on widget or its commit path supplies pointer or keyboard input. Ambiguous provenance is recorded as `other`. Staged values use controller encodings, including the full split value. Their batch operation carries queue and coalescing records through Apply and checked readback or Discard. A Tap that commits a tempo shares the value operation. File edits report the local apply or failure and use the known host value, including full float32 precision, logical switches and catalog model IDs. An absent or unrecognized prior file value is recorded as null. File and staged dial drags submit on release. Opening or canceling a field or selector, a repaint and a same-value edit produce no value event.

The separate `podxt_file_control` IDs cover file-only linked Variax controls, other known file parameters without a matching Live ID, and local Load amp defaults and model pack preview switches. These records contain typed numeric or switch values. Bulk EQ reset, Undo and Redo retain their command records. The value records describe the selected control and omit automatically updated companion fields.

The existing worker keeps one operation through tuner enable, global queries, disable, and dismissal. Library workers keep the operation through identity, addressed reads, checked release or retained-receiver publication, and completion. Automatic tone-bank refresh uses the shell startup attempt operation supplied to the editor. Store records its existing identity and saved-slot preflight, two dispatch frames, typed acknowledgement outcome, and verification readback. Follow carries a physical notice through the queued read and replay. Owned sends and retains use the existing scopes and release behavior. The device hooks record matched replies, known incomplete and rejected replies, timeouts and scheduled retries where the family makes those decisions, with the request and reply kinds, route class and sequence. PODxt addressed reads retain every send, received packet and logical result. Routine empty polls and successful continuity samples are omitted during addressed reads so concurrent operations have room to log their results. Logging adds no device requests.

Presentation-only expanders and disabled widgets follow the shared UI coverage ledger. Device Check and Rig Check have separate action inventories. The #310 paired startup regression and packaged desktop and owner-rig acceptance remain tracked on #320.

Variax Follow draft replay records the physical selection and rendered
working-buffer send with the operation trace. If AskSave intervenes, the
editor records Save, Discard or Cancel on the same operation. The CLI uses
the Follow operation with the same typed selection and send events.
Model names and local backup paths stay out of these events.

The Variax step 3 fixture exercises the existing identity retry and expected-reply logic with a scripted link. PODxt headless editor tests exercise the actual sidebar, confirmation controls, Drive knob and amp switch through scripted transactions. Normal toolbar tests exercise Edit, file copy, picker cancellation, return to the playing tone, one checked read and a separate offline disk save. They verify no device requests for the local actions, the exact fake read exchange, shared operation IDs, filename and tone-name omission, and no repaint events. File and staged headless tests cover pointer and keyboard value commits, mixed-input and ambiguous provenance, cancelled controls, file Undo, staged discard and zero device traffic for local edits. Scripted checks assert retained-route and cached-slot evidence, the 128-tone bank followed by two exact six-request recalls, physical Follow supersession, draft replay, a Store acknowledgement and subsequent readback, and a normal tuner button followed by the exact enable, query and disable traffic.

Headless shell frames exercise the Home Open file button, shortcut admission and blocking, in-editor Open and Save As cancellation, Help → Diagnostics export cancellation, manual detection refusal, startup download Skip, opening a completed device editor, and hiding, restoring, and manually closing sync progress. They also exercise the disabled Close button while busy and timed dismissal after completion. They verify operation IDs, bounded JSON records, route and file privacy, and silence on repaints. The scripted sources verify that the same identity and download counts hold and that detection refusal adds no scan. Native picker and file-manager acceptance remains pending.

### Lane 1 detection and shared transport audit (#333)

Scope reviewed at `83ea853d` and updated after [#339](https://github.com/guirossibrum/VariaxWorkbench/issues/339). The detection directory has no actionable
widgets, shortcuts or picker handlers. The shell owns Detect, its consent
dialog, Retry guitar connection and its driver-reattach consent. The detector
owns admission, worker dispatch, retries and publication. This map follows
the production triggers and the shared crate's native call sites. Scripted
tests check behavior on fake links and sources. Entries marked as gaps lack
the indicated JSONL evidence.

| Detection entry or automatic trigger | Operation and record |
| --- | --- |
| Launch, cadence, confirmed Detect, invalidation during scan, discard on quit | `InventoryRefresh::startup/request/invalidate/discard/poll` keeps one Workbench launch root and one Scan child per request. The worker samples Linux cached metadata or macOS registry metadata without opening an interface. Completion reports observed, empty, failed, stale or cancelled. A confirmed scan is the immediate parent of Initial verification when its accepted inventory creates or readies the attachment. |
| First ready attachment, changed generation, removal, readiness revoked, failed inventory | Reconciliation emits typed presence changes from launch. The exact attachment/generation is kept in memory. Initial work is admitted once when ready. A revoked observation stops applicable workers, invalidates companion proof and prevents stale publication. The worker publishes Stale or Cancelled, with separate cleanup failure when known. |
| Linux Initial, `identity::live::identify/identify_on` | Worker installs `observe_device` before lock and gate checks. A unique cached ALSA card and USB address precede the owned Raw MIDI open. The exchange drains for 200 ms, sends one PODxt identity and polls in at most 100 ms slices until the expected model replies or the three-second deadline expires. The same request sequence reports reply, silence, incomplete input or conflicting identities. The descriptor is checked closed before the guitar route. A failed close is attributed to PODxt and suspends the attachment. |
| Linux guitar identity after Initial, explicit refresh, VerifyGuitarOnReturn, periodic check, driver reattach | Standalone worker or scoped companion installs the operation on the executing thread. Discovery and identity gates surround attachment and binding proof. The Variax identity drains queued USB input before each inquiry and accepts identical replies within the existing three-second window. Its orphan-tail retry stays bounded. During Initial, the Variax open, exchange and release share the Variax verification child. USB release/driver return precedes publication. Explicit reattach verifies an unbound interface and cancel state before claim, then checks release/binding. The recovery claim itself sends no MIDI. Recovery open and driver checks have separate bounded results. |
| macOS Initial, DiscoverGuitar, RefreshGuitar and VerifyGuitarOnReturn | Standalone identity uses synchronous interface 0 before interface 1. Borrowed companion work uses interface 1 only. The gated exact-generation open reports a typed route. The request, matched reply, silence/orphan retry and per-interface finish are observed. Initial/discovery can pause two seconds between silent Variax requests. Cancellation checks and checked finish precede transitions. Interface 0 close failure suspends detection and records PODxt cleanup. |
| Linux passive listener, paired or input-only | Each Listen job runs within its own PODxt operation. Borrowed ALSA open/finish runs under the passive lease. Verified pairing permits the ordered duplex route. Input-only fallback reads in 20 ms slices and ends on a decoded notice, yield, cancel, watch deadline or failure. It sends nothing and closes before releasing the lease. The fallback and timed or foreground stop have bounded lifecycle reasons. Direct reads record packets and errors, with empty slices omitted. |
| macOS paired listener | The worker starts after verified PODxt and eligible USB attachment, under its PODxt operation. It arms interface 0 before admitting companion work. Ordered polls classify ingress through Session. Quit, yield and coverage loss end the run. Stop requests cancellation once. Final polling is capped at 400 ms, then checked release or quarantine follows. The worker lifecycle uses `mac_podxt_interrupt`. USB open, preparation and checked release use the async route. The receiver records submit, re-arm, cancellation, drain and quarantine. |
| Ordered listener foreground `submit/submit_retained`, companion `submit/serve` | PODxt dispatch scopes typed Session exchanges to the supplied caller operation. The listener owns transport open and eventual release. Foreground work that asks for release receives checked completion after close. Retained work keeps the link and validates coverage. A foreground caller with a trace records no offer, pre-admission cancellation or lease loss on its operation. Variax companion threads serialize callbacks by rig generation. Each detector callback installs the identity observer on that thread. |
| VDI loss/return, Follow loss or identity miss, timed verification, lock deferral, startup silence | Ordered notices and Follow disconnect update presence and may revoke proof or queue VerifyGuitarOnReturn. Follow identity miss carries its operation into the retry. The due watch uses a companion under the existing lease or standalone passive identity on Linux. Automatic work is a child of startup or the retained retry cause. Linux watch checks use 3-second absent or 8-second present intervals. macOS eligible work has 500 ms cadence. A changed passive notice keeps its producer as parent when available and is recorded as the cause of the verification it queues. Timed checks and re-arms carry distinct reasons. Ordinary Program Change/save ingress updates in-memory state for editor consumers. |
| Worker cancellation, observer revocation and orderly quit | `Worker::start_traced` scopes the native work. `finish_worker` distinguishes cancelled/stale from verified and keeps known cleanup failures. Companion release is joined before parent link completion. Listener yield, lease loss, spawn refusal, application quit and the macOS quit deadline have bounded reasons. |

Linux PODxt startup publishes a timeout, unverified reply or exchange error before waiting for checked raw MIDI close. If close exceeds two seconds, the verification operation records a WARN release event with reason `release_hung`. The detached thread owns the close, and the detector retains the lease until the close returns or Quit releases it. The card records `identity_busy` when another process holds the rig. Retry starts verification through the normal detector. The CLI equivalent is `device status podxt --yes`.

Discarding ALSA's queued output can clear the software buffer. Raw MIDI close still calls the driver's drain, and the Line 6 drain waits for in-flight USB transfers. That makes the close deadline necessary even if a discard clears the software buffer. The startup path uses its ordinary checked close. [Linux RawMIDI core](https://github.com/torvalds/linux/blob/master/sound/core/rawmidi.c) · [Linux Line 6 MIDI driver](https://github.com/torvalds/linux/blob/master/sound/usb/line6/midi.c).

Linux startup identity emits `IdentityInput` observations before and after each
inquiry. The counts distinguish Variax, PODxt, other identities, malformed
identity input and unrelated messages. The duplicate count is a subset of
replies received after the inquiry. The logs carry no identity bytes or device
identifiers in these observations.

| Shared device entry or native boundary | Scope, transfer and release evidence |
| --- | --- |
| `gate::GatePolicy`, `Session::new/exchange/send`, chunked SysEx | A typed request must agree with link path and caller policy. Blocked requests are recorded before transport writes. Scoped exchanges transfer framing and use the explicit observer before TLS. Send records classify the logical request and sequence. Chunk cancellation is checked at segment boundaries. Partial sends can attempt one existing EOX cleanup and report its success/failure. |
| `Session::poll/poll_with/wait_for_checked/listen_checked` and continuity | Poll records report packet, no packet or failed and classify complete MIDI/SysEx. Logical wait ends with reply, timeout, incomplete, orphan-quiet or failed. Continuity loss revokes coverage and is recorded. Shared checked stop callbacks record Cancelled. I/O and framing failures retain Failed. Idle empty TLS polls are suppressed. Retry policy belongs to the operation; the shared Session makes no general resend. |
| USB inventory and open, `UsbInterfaceLink::open/open_podxt_midi/open_attachment/open_attachment_borrowed/open_variax_attachment_borrowed_checked`, macOS `open_ready_attachment/open_ready_variax_before_claim` | Generic USB open checks its profile and selects a unique match. Attachment variants validate coordinates, descriptors or registry generation before claim; borrowed checked openers recheck permission after handle open. `open_device` or the checked opener wraps native handle open, driver checks/detach, claim and alternate selection in Open. Driver check, detach, claim and alternate selection have individual results. A preparation failure runs checked finish where resources were acquired. Pre-open refusals in the generic variants can occur before Open. Handle-only close via RAII has no interface release to check. |
| USB `write_usb_packets/write_packets`, `read_packet` | Interrupt OUT uses fixed-size chunks with the profile gap, a one-second bound per write and short-write rejection. Interrupt IN uses the caller's bounded timeout clamped to at least 1 ms; timeout returns no packet. Sessions log at message/poll level. Buffers, endpoint coordinates, individual chunks, libusb status and mid-transfer cancellation are outside the existing structured boundary. |
| USB `finish/finish_checked`, `return_variax_driver`, PODxt `return_driver`, explicit `reattach_variax_driver` | Release checks interface and applicable driver binding under the rig lease. Driver return may take a bounded 150 ms retry after a failed proof of binding. Recovery rechecks absence, cancel and stale binding, and verifies finish/return. Interface release and attach attempts have bounded outcomes. The existing driver retry delay is recorded. Drop remains fallback cleanup; raw libusb handle destruction is RAII. |
| Owned ALSA `RawMidiLink::open/open_spec/open_device/finish`, legacy `RawMidiInput::open/read` | Raw MIDI class derives from link path. Card lookup can fail before Open; explicit device open and checked finish record typed boundaries when scoped. Files open O_NONBLOCK. Same descriptor can be checked closed exactly once. Production detection uses the scoped input-only API. The legacy input-only type exposes only Drop and has no in-tree caller. Legacy owned PODxt family fallback caller adoption is tracked by #334. |
| ALSA `RawMidiAttachment::select_podxt_live/revalidate`, `ScopedRawMidiLink/Input::open_attachment_borrowed/finish`, `open_verified_port` | Verified exact route including device-node identity, no-follow open, before/after checks and cancellation. Both public openers and finishes report typed Linux raw MIDI. Failed post-open inspection, replacement or cancellation closes once and now separately records that checked release. The typed open error preserves independent cleanup failure. Drop is an unchecked fallback. |
| ALSA `RawMidiLink::write`, `read_port`, `check_input_overruns` | Partial writes resume remaining bytes within one second. WouldBlock/Interrupted pauses up to 4 ms and retries within the existing bound. Bounded reads return a fragment, no packet or error. The scoped duplex link can sample ALSA XRUN via ioctl. Session records aggregate send, read and continuity. Direct passive reads report received fragments and errors without empty-poll records. |
| macOS async interrupt `PodxtInterruptLink::open_ready/arm/poll/write/read/receive/request_stop/finish/finish_or_quarantine`, `NativeBackend`, `Transfer` | Same ready generation and underlying USB claim. Session reports the async route at the logical send/poll. Receiver maintains one transfer ticket and checks callback status/count. Short scheduler deadlines retain the submitted transfer; terminal loss produces a gap, with only a trustworthy prefix retained. libusb event waits are sliced to 2 ms and Interrupted is retried in the existing window. Cancel is requested once. A consumed terminal completion permits checked release. A pending callback keeps buffer, claim and lease quarantined. Submit and re-arm, cancel, terminal drain or first drain error, checked release and quarantine have bounded observations. |
| WinMM `Route::observe/probe_identity`, `NativeBackend`, `native/{topology,long}` | Candidate only. Topology notification registration, inventory/pairing and epoch changes bind directional endpoints. Gate and cancellation precede open. Input/output open, header prepare/queue/start, one long identity send and callback receive share a two-second exchange window. The reply must belong to this receive window. No identity resend. Each attempted direction runs stop where applicable, reset, buffer return, unprepare and close against a separate two-second release deadline. Release failures quarantine. Topology teardown unregisters notifications. Typed internal Refusal and release results exist but there is no shipped caller, Session observer, or structured per-stage WinMM record. |
| `DeviceLock`, `FollowDeviceLock`, `PassiveDeviceLock`, inherited owner-tool lock | Local and file leases serialize work. File open/create/reopen rejects non-regular files. Foreground marks intent, retries a contested intent once after 4 ms and waits up to 100 ms or 10 seconds for the rig, depending on Follow. Cancellable download admission retries busy at 60 ms with no device open. Passive checks yield, and failed Follow cleanup refuses a waiting acquisition. Admission distinguishes contention, failure and cancellation. Rig wait and download wait record bounded terminal facts. Follow records its handoff result and checked cleanup failure. Lock-file handles release through RAII and inherited clones hold the same lease. |

Structured observers use enum labels, route classes, bounded statuses,
timings and opaque operation/exchange IDs. Attachments, device paths,
addresses, registry IDs, WinMM instance/interface identifiers, serials,
firmware identity bytes, preset names/data and OS error strings stay out
of these records. UI statuses, stderr and the legacy packet `Log::line`
are separate sinks. The JSONL cleanup test uses a synthetic attachment and
checks that its private coordinate is absent. Reports here use no native
device samples.

The #339 lossless fixtures verify the immediate scan and notice operation IDs
and the Initial Variax wire and verification operation against an unchanged
script. Injected transport failures exercise recovery open, USB claim and
alternate selection, driver return, ALSA passive read, cancellation with
independent checked close failure, and macOS submit, re-arm, cancel, drain,
release and quarantine. Native package and rig spot-checks remain pending.

| Remaining gap | Issue and owner |
| --- | --- |
| Add candidate-specific WinMM operation and boundary evidence if that route moves into product acceptance. Native Linux/macOS physical release and the Windows candidate need hardware evidence for their applicable profiles. | #333 follow-up, Lane 1 for candidate instrumentation and Gatekeeper/owner for native verification. |

### Lane 4 PODxt coverage audit (#333)

The audit covers the production stage, Tone Locker and PODxt diagnostics in
`src/families/podxt/` and protocol entry points in
`crates/line6-devices/src/family/podxt/`. It follows clickable and editable
responses, dials, drag and drop, shortcut and focus handlers, popup decisions
and picker callbacks through their normal callers. The older compatibility
widgets are reachable only in tests (`legacy_control_widgets`). Disabled
controls and presentation-only expanders and pick lists are excluded. Text
fields stage invalid names, invalid metadata and consent phrases locally. Valid
PODxt tone name and metadata changes update the working tone as typed. The table
maps their submission and discard decisions. Selection records carry bounded
old/new values. File and Locker file lists use zero-based local ordinals.
Discarded text records contain the action and disposition without the draft,
its field, or a local identifier. Tests described as behavioral exercise the
route without asserting its JSON records.

| Widget or decision | Record |
| --- | --- |
| File actions menu, Open file editor, and Back to playing tone | `file_actions`, `open_file_editor`, `back_to_playing_tone`, accepted |
| Open button and shell Open shortcut into PODxt, import backup folder, New Tone, New Bundle, New Collection | `open_tone_file`, `import_library_backup`, `new_tone`, `new_bundle`, `new_collection`. The picker records queued or blocked, then accepted or cancelled. Parse or construction records applied, failed or a queued unsaved-edits prompt. |
| Shell Edit history and the Tone Locker history controls | The shell records the invocation. PODxt reports a file, live stage, device Locker or library browser history action with its outcome. The live result shares the direct sender’s operation and transport evidence. |
| Save copy from File actions or shell Save As, export file tone list, Revert / Confirm / Cancel, Undo / Redo from stage or shell keyboard | `save_copy`, `export_file_tone_list`, `revert_file_edits`, `confirm_file_revert`, `cancel_file_revert`, `undo_file_edit`, `redo_file_edit`. Picker and local save/export outcomes are correlated. Shell logs shortcut origin before dispatch. |
| Open another PODxt document, Save copy and open, Discard and open, Cancel | `save_copy_and_open` logs its picker and local save, then applies the original pending document on that document operation. `discard_and_open` and `cancel_open` carry the pending open operation when supplied. |
| Close decision tree for modified Locker, staged tone, retained drafts, dirty file or bank and outstanding AMP/EQ work | `keep_editing_on_close`, `discard_locker_changes_on_close`, `discard_staged_edits_on_close`, `discard_drafts_on_close`, `save_tone_and_close`, `discard_tone_on_close`, `save_bank_and_close`, `discard_bank_on_close`, `apply_pending_amp_on_close`, `discard_pending_amp_on_close`, `apply_pending_eq_reset_on_close`, `discard_pending_eq_reset_on_close`. Save routes retain file results. |
| Tone name and metadata text changes | `apply_name`, `apply_metadata` with accepted and typed result. Draft text is excluded. |
| File bank and tone rows, Manage entry, Duplicate, Remove, Move up and Move down | `select_file_bank`, `select_file_tone`, `manage_entry`, `duplicate_entry`, `remove_entry`, `move_entry_up`, `move_entry_down`, with list-local old/new ordinals for selections and typed outcomes for Duplicate, Remove and Move. |
| Channel sidebar in Live, Edit/historical/backup row activation, context menu Open as file copy, Edit a file copy | Live uses `podxt_channel` and typed channel evidence. File paths use `view_channel_copy`, `open_channel_copy`, `edit_playing_copy` with accepted or blocked, then decode or pending document outcome. Opening the context menu itself is presentation only. |
| Signal-chain block selection, bypass/toggle, pre/post drag or accessible placement, EQ reset | `select_stage_block`, `reset_eq` with result. Enable and route changes use typed switch and choice values. Block selection records old/new block IDs. |
| Stage model/Cab/Mic and every rendered stage selector or dial, compact Tempo/Pedal/Tweak/linked family/model, Tap, file Load amp defaults and pack switches | `podxt_control` or `podxt_file_control` with typed old/new values and disposition. File and staged commits include acting-widget provenance. Live reports encoded changes and batch queue/coalescing without input provenance. Identical edits, opening or cancelling an editor and repaint emit no value change. `tap_tempo` also covers the first tap. `open_model_packs` covers the menu. |
| Tone Locker open, explicit Close, Escape, embedded window X and native viewport close | `open_tone_locker`, `close_tone_locker`; the four close routes converge on one accepted record with acting-button, keyboard or native viewport provenance where available. |
| Locker Choose folder, select/open/copy file tone, save clipboard, select/open backup slot, drop device tone into file list | `choose_file_folder`, `select_locker_file`, `open_locker_file`, `copy_locker_file_tone`, `save_locker_clipboard`, `select_backup_slot`, `open_backup_copy`, `save_dropped_device_copy`. Picker, load, copy and drop-save results use the initiating operation. Rejected targets and abandoned drags record their direction and disposition. |
| Locker Read/Cancel library, Save backup, Stage bundle, Export device list, select/open/copy device tone, stage clipboard or editor tone, drop file onto slot, stage rename, review/close channel preview | `read_library`, `cancel_library_read`, `save_device_backup`, `stage_device_bundle`, `export_device_list`, `select_device_slot`, `open_device_copy`, `copy_device_tone`, `stage_clipboard_tone`, `stage_editor_tone`, `stage_dropped_locker_tone`, `stage_slot_rename`, `review_locker_channel`, `dismiss_locker_channel_review`. Typed picker and action outcomes where applicable. Review is local. |
| Locker Sync all or selected, revert selected or all, choose backup, prepare next slot, cancel Sync | `queue_sync`, `queue_selected_slot`, `revert_selected_slot`, `revert_staged_slots`, `choose_sync_backup`, `prepare_sync_slot`, `cancel_sync`, then `store_sync_slot` for each confirmed dispatch. Every per-slot Store operation is a child of the initiating queue, including its transport and checked release. |
| Edit, Live, Read playing tone, Show staged tone, Apply/Discard staged, request/cancel live Undo, channel confirm, Cancel switch or Escape | `enter_edit`, `enter_live`, `read_playing_tone`, `view_staged_tone`, `apply_staged_edits`, `discard_staged_edits`, `undo_live_edits`, `cancel_live_undo`, `confirm_channel_switch`, `cancel_channel_switch`. Batch and recall choices retain their operation. |
| Toolbar Tuner, Ctrl/Command+T, X or Escape, terminal Dismiss, advanced Stop | `open_tuner`, `stop_tuner`, `dismiss_tuner`, correlated with the active tuner worker. Stop and Dismiss record pointer or keyboard provenance. Resize and persisted window geometry are presentation. |
| Diagnostics tone/packs/globals/library reads, read cancellation, Recover/End edit session, Verify backup and whole-tone resend | `read_diagnostic_tone`, `read_diagnostic_packs`, `read_diagnostic_globals`, `read_library`, `cancel_diagnostic_read`, `cancel_library_read`, `recover_edit_session`, `end_edit_session`, `verify_whole_tone_backup`, `resend_whole_tone`. Show control values and diagnostics disclosures are presentation. |
| Current Store open/close, backup verification, original bank/slot picker, original/current/Sync confirmed Store and cancel before dispatch | `review_current_store`, `close_current_store`, `verify_current_store_backup`, `verify_original_store_backup`, `select_store_bank`, `select_store_slot`, `store_original_slot`, `store_current_tone`, `store_sync_slot`, `cancel_store`. The confirmation text stays local. Original Store selections record old/new banks and addressed slots. |

Family functions receive an already gated `Session`. Application entry points
install `observe_device` on the executing worker or ordered receiver. The
transport adapter that owns the link reports checked release where it does one.
The table marks caller-owned routes separately. Request/response records are
classified labels and optional sequence, route and elapsed time. A successful
send is not a successful readback. Only procedures that already retry do so
with an observer installed.

| Device entry point | Scope and observed outcomes |
| --- | --- |
| Current/Library/ToneBank/Packs/Globals/Follow diagnostics, startup tone and auto bank refresh (`platform_read`, ordered bank dispatch, `read_live*`, `read_verified_current_tone`, `read_stored_tone*`, `read_packs`, `read_global`, `read_status`) | Read command, or the shell's startup operation, scopes the owned or ordered worker. Typed identity, global/packs/playing/stored requests and replies, incomplete/orphan/timeout, retry and cancellation outcomes. Ordered work records retained coverage or checked release. Owned macOS records checked release. The owned Linux fallback checks close under the same worker operation and blocks the route on failure. |
| Physical Follow, passive Follow, `follow_window`, `follow_action`, `listen_channel_recall` | Linux attachment notice to read and replay; macOS passive lease under `follow_playing_tone`, with queued reschedule on yield, qualified replies, latest notice, cancellation/discard and checked release. Family passive listen is caller-scoped. |
| Live Get, Recall and return, cached recall, draft replay, Controls/Send and Undo (`get_editor_buffer*`, `recall_editor_channel`, `recall_live_channel*`, `try_cached_recall`, `restore_channel`, `playing_channel`, `edit_editor_buffer`, `send_whole_tone`) | Ordered dispatch or `platform_edit` uses recall/control/command scope. Records identify source comparison and consent outcomes, lock retry, requests/replies, partial or stale evidence, cancellation and checked release where performed. Native checked Recall, Follow, replay, Controls and Undo use scoped Linux MIDI or checked macOS USB. Get and whole-tone Send also check close when they use the owned fallback. Standalone return is scoped by its rig/probe caller. |
| Tuner (`ReadCommand::Tuner`, `tuner_window`, family `tuner`) | Panel uses read scope. The family emits enable, note/deviation global replies or deadlines and disable cleanup. A successful stop retains the ordered receiver when borrowed. The owned connection uses checked release. A cancelled tuner still disables once enabled. A physical off notice ends the editor and CLI session without an off echo. Release failure remains visible. Standalone family tuner inherits the caller scope. |
| Original/current/Sync Store (`platform_store`, `store_tone*`) | Worker scopes identity, addressed preflight, two write frames, ACK success/refusal/timeout, addressed verify and release. Cancellation competes with the dispatch boundary. After dispatch the existing transaction never retries the write. An uncertain owned Linux close fails the Store and blocks the route until reconnection. |
| Library snapshot and proof (`read_library`, `capture_library`, Linux `LinuxSnapshotAttachment`, macOS `capture_macos_usb_library`) | Caller owns the operation. Native adapters check finalization. Fresh capture now forwards route class, records identity/current/299 addressed locations/current return through the existing family observer and carries cancellation on the Linux wrapper. No normal Workbench caller of the proof adapter was found. Device Check uses its own scoped library worker. |
| Other family callers (`identify_podxt_live`, `discover_unique_identity`, `read_current`, `find_channel`, `switch_channel*`, `listen`, `stomp_test`, `live_edit_test`, `live_settings_test`, `apply_live_settings`, `release_variax_control`, `set_linked_variax_model`) | Family Session emits typed traffic when scoped. Shared detection owns discovery/retained receiver. Rig Check owns step context and port release. Probe or CLI callers use their own capture/log and transport; a family function alone cannot establish a Workbench session operation or checked release. |
| Standalone #242 recall evidence (`recall_diagnostic::observe`, `podxt-recall-evidence`) | Caller holds the verified PODxt link. The family sends identity and before/after Channel and Edited queries inside fixed windows. A failed window stops the sequence without retry. Typed window outcomes and raw reply evidence go to the probe callback. This is an owner probe with its own local output, outside the Workbench JSONL operation. |
| Separate firmware evidence `firmware_read::read` | The PODxt approval check runs before identity. See the [generated switch state](../switch-state.md). Scripted internal flow validates read-only identity/current/all slots/closing. There is no normal Workbench caller; a future caller owns scope and release. Raw evidence callback stays outside the session log. |

Privacy review followed arguments from producers through the session JSON
serializer. Commands carry closed IDs/dispositions and control changes use
catalog/controller/host encodings. Transport records serialize named request
and reply kinds, route class, sequence and duration. The recall path records
bounded channel and controller differences and an evidence category for name
mismatch and opaque fields. It does not send names, arbitrary errors, backup
or picker paths, endpoint serials, or raw reply/preset bytes to the JSON sink.
The raw file, firmware and probe data APIs are outside that sink. The
normal-frame copy cases assert private names are absent and issue zero
device requests.

The #334 Linux fixture `owned_linux_current_read_checks_close_once_and_quarantines_failure`
uses the same owned-link wrapper as Read, Store, Get and Send. Both close outcomes
use the same two-frame diagnostic transcript under the rig lock. A close
failure suppresses a clean result and blocks further operations until the
device reconnects. Library results are adopted only after successful release.
One-shot diagnostic values wait for release, and the tuner retains its
streaming samples while listening. The script asserts route, checked release
and omission of private names and error details.

Remaining under #320/#333, with owners:

- Lane 2 (#331) owns the Rig Check PODxt operations and step context. Lane 5
  owns standalone probe paths in the #333 audit. The Gatekeeper and owner
  own packaged/native picker, port and hardware acceptance (#320).

PODxt verification gaps include normal-frame New and original Store
destination or picker actions, JSON assertions for Revert confirmation and
tone-list export, individual diagnostics commands and pickers, and native
Tone Locker viewport behavior. Standalone family and probe tests exercise
requests and refusals. Shared JSONL coverage for standalone probe invocations
remains outside the editor inventory.

### Variax family transaction inventory

The Variax family emits closed protocol observations through the device session observer. The observation includes the operation, outcome, optional reply category and reason, and the request attempt for identity, metadata and buffer reads. A preset position, when known, is zero-based in bank-major order (0–59). Sweep totals are bounded to 60 presets and 12 bank names. Variax records omit device identifiers, control values, names, raw reply data and display errors.

| Procedure | Observed protocol decisions |
| --- | --- |
| Identity and preflight | Expected identity, silence, orphan tail, incomplete reply, unrelated traffic, existing resend decision, and supported-identity check. Save preflight includes the separately authorized post-release inquiry when the caller runs it. |
| Settings and library | Metadata block replies, buffer and bank-name outcomes, selected and read preset positions, sweep completion or partial totals, unique/absent/ambiguous original match, and return read-back result. |
| Follow and listen | Identity admission, session setup, classified input and discarded replies. Follow program changes carry a preset position. Knob and tuning-override events carry their categories only. |
| Writes and other reads | Full upload, difference and store acknowledgement, store and edit read-back, bank rename, slot and firmware-evidence reads, and string-level RAM read, edit verification and store request. |
| Cleanup | Session-off, bridge-off and DSP restoration send outcomes. Native descriptor release is recorded by the transport or worker that owns it. |

The scripted startup failure runs the production refresh procedure with an orphan tail followed by an incomplete second identity and verifies that the sweep never starts. A separate scripted partial sweep verifies bank-read timeout, unique match, verified return and failed bridge release in order. Both compare the entire outgoing sequence and simulated elapsed time with the observer disabled. Editor worker correlation, same-session reuse and full app acceptance are tracked in #320, #324 and #327.

### Rig Check session log

Opening the Rig Check wizard or a text-mode run starts a local session log.
The path is `Documents/Rig Check/log/rig-check/workbench-session-<20-digit Unix milliseconds>-<unique suffix>.jsonl`
under the Workbench platform data root listed above. Rig Check honors the
absolute `VARIAX_WORKBENCH_DATA_DIR` override. Report output selection through
`--out` continues to select the report directory. The log uses the shared
profile, size, retention and drop-reporting rules. Catalogue printing, audio
comparison and mockup generation exit without starting a session log.

`rig_check` records identify practice or real mode, runner phase and catalogue
step where applicable. A catalogue attempt has one operation ID. Checked port
boundaries and observed PODxt and Variax exchanges point to it using
`parent_operation`. The port records logical direct USB, relayed USB, raw
MIDI or simulated routes. Native transport
records can carry a more specific route. INFO and higher levels preserve
stage admission and results, claim and checked release, retries, cancellation,
and Variax preflight, sweep and preset return under TRACE queue pressure.
INFO also records consent, Run, Skip, Stop, retry and guided controls,
listening answers, typed save decisions, result choices and prompt
interruptions. Back and other review controls use TRACE. Logs omit entered text, identifiers,
paths, raw transport data, and report-only comparisons and evidence.

| Entry points | Recorded coverage |
| --- | --- |
| Runner, port and device session wrappers | Admission, refused or skipped stage outcomes, cancellation, claimed or reused link, and checked open/release. |
| PODxt identity and reads | Identity and current tone, playing-channel query, Channel 1A, editor Get and the 299-entry sweep across tones, amp setups and FX setups. Steps use their existing attempt budgets. Retry facts carry the next attempt and the timeout, incomplete reply or orphan-tail reason. The separate one-bank step was retired in #277. |
| PODxt store and checked release | Backup and slot preflight, confirmation choice, store and commit sends, acknowledgement or timeout, slot read-back and final verification. On direct USB, checked PODxt release is correlated to the stage that caused the interface change or cleanup. |
| Variax identity, program, settings and library reads | Existing identity and startup checks, current and selected reads, family sweep, original-preset return and verification. |
| Guided selector, knobs and VDI recovery | Follow categories, whether the expected change was seen, and disconnect and re-verification outcomes. |
| Variax audition, live edit, save and Sync | Family upload and readback, save preflight and reopen, typed confirmation result, acknowledgement or silent timeout, restore and Sync. |
| Firmware evidence, continuation, pending recovery and rig guard | Stage results, read-only revalidation and recovery, final checks and release. |
| Accidental Skip recovery (#276) | INFO `open_skipped_check` records opening confirmation, opening the card or cancelling. Explicit Run opens a `skip_recovery` operation for the original catalogue ID. INFO `run_skipped_check` records acceptance and the applied, failed, blocked or cancelled outcome. Existing device boundaries and stage outcomes correlate with the recovery operation. |

PODxt transport events carry typed request and reply classes. The optional
stored-read end marker has its own received class, including when a packet
also finishes a dump. The library sweep keeps logical sends and replies and
omits routine packet fragments to preserve space for later stages. Its bank
boundaries, retry decisions, verification and checked release are retained
at INFO or higher.

Fake relayed and direct USB runs compare the outgoing sequence, each transport write and
its simulated timestamp, total elapsed time, confirmation cards and rendered
report with logging enabled and disabled. The report comparison fixes its wall-clock fields. The scripted
failures exercise identity retry, timeout, cancellation and checked release,
including release failure with the WARN filter. A scripted run holds the
writer while TRACE saturates the queue, then verifies correlated milestones
and per-severity drop counts. PODxt fixtures exercise current-tone retry,
both packet shapes of the optional end marker, rejected replies, cancellation,
the bank sweep, verified and silent stores, and checked release success and
failure. Packaged acceptance and hardware verification are pending.

### Variax editor audit (Lane 3, #333)

The inventory covers `src/families/variax/` and the family views it renders.
The source pass searched widget constructors and responses, pointer gestures,
keyboard handling, menu and modal returns, picker calls and continuations, and
device thread and companion entry points. Plain combo-box disclosure, scrolling,
focus traversal, text selection, tooltips and disabled controls are
presentation. Native picker choices reach the editor as a typed completion.
Keyboard activation of a focused button, menu item, link or choice uses the
same route as pointer activation. Explicit Enter, Escape and Ctrl routes
are called out below. The shell opens Help from the toolbar or the question-mark shortcut.

Family UI records use TRACE, endpoint `variax`, and control and action kind
`variax_editor`. The table uses the serialized action IDs. **Log** means the
test asserts records. **Frame** means a headless widget or shell test checks
behavior. **Script** means a direct editor or scripted device check. Rows with
Frame or Script evidence alone have a test coverage gap for the serialized
record itself, tracked below.

| Surface | Record and disposition |
| --- | --- |
| Blank/editor views, Open file, Open library backup (also in bank chooser), Choose factory firmware (also in Preferences) | `command` for `open_file`, `open_library_backup` or `open_factory_archive`, followed by the picker stages below |
| Shell Open/Ctrl+O, Save/Ctrl+S, Save As/Ctrl+Shift+S, Save a copy, Undo/Ctrl+Z, Redo/Ctrl+Shift+Z | Shell `shell_command` covers admission and shortcut provenance. The family records `command_result` for in-place Save and Undo/Redo and reports picker outcomes below |
| Edit menu and Revert to original | Shell `editor_edit_menu` and `revert_to_original` record menu admission. The family records the result on the same operation. A connected restore also records `live_dispatch` and the existing working-buffer transport observations. |
| Bank/folder dropdown and model-slot UI, pointer and focused keyboard | `selection` with old/new bank and slot, applied, no-op or failed |
| Slot context menu, right-click; Edit, Load, Rename, Copy and Paste | `slot_command` with command, current/target position and input. Edit/Load use selection outcome, Rename requests text focus, Copy/Paste report local apply/failure |
| Body type, Pickups and Controls tabs | `inspector`, old/new tab, applied or no-op |
| Guitar artwork press (body or pickup), pickup double-click, drag position, drag angle and Ctrl fine rotation | Shared `body_select`, `pickup_select`, `pickup_enable`, `pickup_position` and `pickup_angle` identify the logical pickup slot across paint order and missing art. Family edit records carry the matching model slot and disposition |
| Body and both pickup model choices, both pickup Enable and Front, reverse pickup 2 phase and wire in series | `model` (family model IDs and slot), `model_enabled`, `front_pickup`, `parameter_switch`; typed old/new and apply/no-op/failure as applicable |
| Both pickup Position, Angle and Level; tone or sitar drone position; nonfinite Reset to minimum | `parameter_number` with slot/parameter, finite old/new or null old, gesture and result. Each emitted slider change shares its drag operation. Reset has a separate activation |
| Standard positions for either pickup, select catalogue entry, OK/Cancel/Escape/backdrop | `command/pickup_positions`, `pickup_position` with pickup slot and option indices, `decision/pickup_positions` confirm outcome or cancellation |
| Volume resistance and taper; tone resistance and capacitance, Save tone-knob position, Auto-select Tone/Volume defaults | `parameter_number` (choice), `parameter_integer`, `parameter_switch`, `auto_select_controls`. Old/new typed values and applied, no-op or failure |
| Model name, author and notes | `text_edited` with field and disposition. Abandoned name and author drafts carry a cancellation disposition. Draft text stays private |
| Preferences, Artwork folder, Body definitions folder, factory archive, default-author draft, Save/Cancel/Escape/backdrop | Corresponding `command` and `picker_result`. Save/default-author validation and Cancel produce `decision/preferences`. Draft keystrokes omitted |
| Variax Help repository Refresh and links | `command/refresh_repository`; `help_link` with fixed destination ID (G1 procedure, G1 test, phase two, phase three, complete presets, custom tunings, offline results, calculation reference, project board, issues, pull requests), input and accepted intent |
| Factory selector reference button, Enter and Escape; click outside or toggle off | `command/factory_reference`, `decision/factory_reference` for Escape. Trigger activation is recorded on toggle off. Outside click is presentation-only dismissal of a read-only reference |
| Alternate tuning Enable, Lock, Reset, Flatten, Sharpen, Presets, six shift fields and neck lanes | Shared controls report accepted values and gestures. Family `tuning_shifts` publishes applied resets and transpositions. Family `tuning_shift` carries the string, old and new shift, release-frame flag and apply disposition |
| Twelve-string per-string Mix and Detune, linked Mix, Zero detune | `parameter_number` with string parameter, dial gesture and old/new for the acting control. Distinct drag values share an operation. Linked companions are derived. `reset_detune` carries six old/new values and apply/no-op |
| Built-in tuning menu choices and Manage tuning presets | `tuning_shifts` (six old/new shifts and Enable), `command/manage_tuning_presets` |
| Tuning management rows (including double-click to Load), Load Selected, Save Current, name draft and Save/Enter, replace/delete confirmation, Done/Cancel/Escape/backdrop | `tuning_selection` carries choice indices. `decision/tuning_presets` records load, add, save, delete, confirm and cancel. Abandoned name drafts carry a field and cancellation disposition |
| New Variax file menu, model/bank/collection, convert backup, empty collection Add default model | `open_new_file_menu`, `new_model`, `new_library`, `new_collection`, `convert_library_backup`, `add_default_model` command intent; pickers below |
| Editor save destination replacement | `save_replacement` decision records `replaced`, `cancelled` or `refused` without a filename. Editor session `save-as FILE [--replace]` and Variax `new-model FILE [--replace]` cover the shared confirmation. |
| Model actions and Library actions menus; Save model as, Replace slot with model file, Revert edits, Rename bank/folder, Export HTML | Typed menu and command intents `open_model_menu`, `open_library_menu`, `save_slot`, `replace_slot`, `revert_slot`, `rename_bank`, `export_html` |
| Replacement confirmation; bank rename draft plus Rename/Enter; Cancel/Escape/backdrop | `decision/slot_replacement` and `decision/bank_rename` with confirm applied, blocked or failed, or cancelled |
| File-mode target, Place in slot, Return to Library | `selection` carries old/new position and outcome. Place in slot and Return to Library emit command intent and typed `command_result` |
| Model and bank clipboard/Swap Buffer, copy into either buffer, paste from either buffer, swap with Swap Buffer; confirmation and Cancel/Escape/backdrop | `transfer` with copy, paste or swap, typed buffer and admission/result; `decision/slot_transfer` reports local confirm outcome or cancellation |
| Dirty Open, Get Edit Buffer, backup, downloaded library, new-file and close continuations; Save and continue, Save As, Save a copy, Keep editing, Discard changes | `decision/unsaved_changes` carries Save, Save As, Discard or Cancel on the initiating family operation. Deferred work publishes its typed picker, command or device outcome on that operation |
| Native picker completion through editor services | `picker_admission` and `picker_result` carry command, stage and disposition on one operation. Backup conversion identifies source and destination. A removed editor records Cancelled without using the returned path |
| Guitar actions menu, Download, Keep editing/Download and keep/Download and replace/Escape/backdrop, Open downloaded library | `open_guitar_menu`, `download`, `open_downloaded_library`, `decision/download` and publication lifecycle. Opening a retained download emits a typed `command_result` |
| Guitar Follow toggle and Copy Follow error | `follow` old/new enable, accepted or cancelled; `command/copy_follow_error` records the click only. Error disclosure opens a read-only popup. The clipboard copy is explicit |
| Live editing toggle, Send Edit Buffer, Read current model from guitar, live update and explicit selection | `live_editing` records toggle intent. Family edits and explicit selection carry their operation through `live_dispatch` queue, coalesce, supersede, hold-off and dispatch stages, the transport scope, and the checked terminal outcome |
| Variax librarian audition and Cancel (#463) | `audition_library_model` command and `live_dispatch` share the file-load operation. The GUI and CLI record `librarian_audition` with `restore: true` for the retained-buffer send outcome and `restore: false` for audition. The CLI logs the Cancel decision before the confirmed resend. Transport records carry the full-upload classification without model names or paths. |
| Variax Refresh and Sync playback (#463) | The existing sweep, DSP restore, preset-select and full-upload events record wire order. Sync records verified progress and reports cancellation after the final positioned reselection. Startup playback failure uses `working_buffer_restore_failed` or `post_refresh_playback_failed`. |
| Sync, Write to device and Read unmodified context actions; nothing-to-do OK, choose Save modified or Revert, final Overwrite or Read unmodified, Cancel/Escape/backdrop and Cancel remaining work | `command/sync` or `slot_command` intent with position; `decision/sync` acknowledge, write, read, confirm or cancel with the same operation, followed by typed worker outcome |
| String Volume Setup, six sliders, OK and Cancel | `command/string_volume` and `decision/string_volume` carry dialog intent and completion. Each slider change has a child operation with `string_level`, the ordered `string_preview` disposition and the RAM send. |
| Shell progress Cancel read, tab close and quit while a Variax action is in progress | Shell command records the user intent. Family worker or checked teardown publishes available lifecycle below |

#### Device operation entry points

| Editor entry and observer | Evidence included |
| --- | --- |
| Manual Download, automatic download from verified attachment, shell connection-sync attempt (`Refresh::start`) | Native worker scopes direct reads and the companion callback scopes paired reads. Route and lifecycle cover fresh attempt, stale result, interrupted verification, detach, retry, completion and same-session RAM reuse. Shared scope covers identity/preflight, sweep, preset return, Session requests/replies/waits and checked USB release. Shell owns consent, automatic retry schedule and user progress cancel. Retained companion transport releases under its owner |
| Default or explicit Guitar Follow, revalidation/restart, passive lease, paired companion, foreground yield, close (`Follow::start`, `read_on_companion`) | Child of Follow intent or verification. Both standalone worker and companion job scope requests/replies/timeouts. Typed Follow observation covers preflight and listener outcomes, busy, yield, stop, wait for verification and resume. Standalone checked finish and paired owner cleanup use the existing release paths. Failure and unexpected stop carry bounded listener reasons; a failed Follow release records `cleanup_cause: release_unconfirmed` separately from the release trigger. |
| Manual and debounced edit-buffer upload, selected local draft upload, exact stored recall and fallback, Get Edit Buffer (`LiveEdit::start`, `EditorDevice::{send,recall,get}`) | One editor operation scopes worker identity, full/difference send, readback, recall and fallback, and checked reopen/release. Family steps and Session supply retry and timeout observations for the procedures that use them |
| Read Unmodified, selected Write to device and modified-position Sync (`start_device_sync`, `procedure_device::sync`) | Worker scope covers checked open, identity, per-position processing and release. Shared observations cover slot select/read, pre-store verification, the single acknowledgement wait, timeout and readback. Confirmation, cancellation and final disposition carry the initiating operation. Read-only path omits store by design |
| String Volume Setup worker, initial read, ordered RAM updates, Cancel restore or one store (`edit_attached`, `run_dialog`) | The dialog operation scopes checked USB open and release, the initial RAM read, and the final restore or store. Each live slider update has a child operation. The separate test CLI logs the extended RAM backup and read-back. |

Family scope is entered on the worker thread, including inside the
companion's submitted callback. Checked native opens and finishes use
the shared observer; a refused open has no link to release. A companion that
still owns the link delegates physical release to its owning connection
operation. Offline startup cache, file transfer buffers, firmware archive
verification and HTML export have no device entry points.

#### Privacy and remaining gaps

Combined Read Unmodified, selected Write to device and modified-position Sync evidence remains pending.

Variax records carry closed action, decision, reason and outcome enums plus
typed control values, model/parameter IDs and position or choice indices.
They exclude user text including preset, bank, tuning and author names, file
and backup paths, serials and identity contents, arbitrary error strings, and
raw preset or transport bytes. The Help records omit URLs and checkout
details. Picker callbacks retain paths only for the file operation.
The native worker's display strings, wire words shown in String Volume
status, and explicit Copy Follow error clipboard content stay outside the
log. Typed prior control values can reflect an out-of-range imported file
value. Shared validators and the finite numeric requirement apply where
provided by the producer. Log fixtures check private sentinel values and
repaint silence. The fixture coverage is narrower than the producer review.

| Open item | Owner and tracker |
| --- | --- |
| Finish shell Open/Save/Save As invocation routing and verify the shell-to-family commands in one trace. The family retains that trace through picker admission, discard, continuations and outcomes | Lane 6, #336 |
| Verify packaged native picker, route admission and existing owner-approved hardware behaviors. Native sub-operation/companion teardown and lower-level transport coverage are shared across lanes | Owner for real rig and package acceptance, Lanes 1/5/6 for shared tracing, #320/#324/#326 |

The #335 follow-up adds operation correlation and fixture coverage. Debounce,
recall admission, restore and gate rules are the same device procedures.

## #333 Lane 6 audit

Scope starts at the Workbench shell, the Device Check UI in `src/gui.rs`, the
session-log schema and sink, and release packaging. Shared widget producers
and the HD500X editor audit belong to Lane 2. The table follows the normal
entry points. A cited behavior test proves routing or admission. A cited log
test also checks JSONL. Disabled controls, focus movement, report text
selection, Details/Reports expanders, and file-manager UI after handoff are
presentation or platform interactions.

| Workbench surface | Record and disposition |
| --- | --- |
| Main/start toolbar and Home Open, editor Open/Open in new tab, Ctrl/Cmd+O | `open_file` or `open_in_editor`, button or shortcut. Blocked by existing admission rules, queued on picker entry, cancelled on dismissal. A chosen file is accepted by the editor boundary or applied/failed by the shell's own file router. |
| Save, Save As, Save copy, Ctrl/Cmd+S and Shift variant, Undo and Redo via Ctrl/Cmd+Z and Shift variant | `save`, `save_as`, `save_copy`, `undo`, `redo`. Buffer/file commands report admission or block, and a shell-routed save picker reports queued and its selected/cancelled response under the same operation. File results logged by the owning editor where instrumented. Text-entry focus retains its own history. |
| Home and tab selection/close, native Workbench close, Ctrl+Q, dirty-tab local/close prompts | `home`, `select_tab`, `close_tab`, `quit`, `cancel_close`. The shell records selection, accepted or blocked close, and cancelled continuation. Each family owns the Save/Discard/Keep editing decisions and deferred family picker. The close operation records its terminal result. A checked editor release has a family child operation. |
| Offline menu, family menu/card choices, connection Edit offline and family choices | `offline_menu`, `new_offline_tab`, `edit_offline`, `open_offline_editor`. Menu invocation is accepted. Editor creation reports applied, blocked, or failed. |
| Home Open editor and Open connected editors, startup result Open editor | `open_connected_editor` and `open_connected_editors`. Selection is applied or blocked. Startup Open editor uses the invocation for route and progress disposition, including opening while other work remains. Keyboard focus can activate buttons. |
| Show, Hide and Close sync progress, download/allow, skip, retry, editor read Cancel read | `show_sync_progress`, `hide_sync_progress`, `close_sync_progress`, `allow_download`, `skip_download`, `retry_download`, `cancel_editor_read`. Admitted commands report applied, queued, blocked or cancelled as appropriate. Window drag/resize and timed dismissal have no action. |
| Manual Detect devices, retry guitar, scan/driver-recovery Yes or No, modal dismissal | `detect_devices`, `retry_guitar`, `confirm_detection`, `confirm_guitar_recovery`. Opening the prompt is accepted; confirmation queues or is blocked; No/backdrop/Escape cancels. The scan/identity trace is a discovery operation. |
| Tools menu, Device Check, Recording, Help button and `?`, Help close, Diagnostics and Diagnostics close | `tools_menu`, `open_device_check`, `open_recording`, `help`, `diagnostics`. Typed intent records identify admission or applied change. Main shell menu dismissal and generic window positioning are presentation. |
| Diagnostics Open log folder and Export session log, cancelled/discarded picker and async outcomes | `open_log_folder` and `export_session_log`. Each invocation retains its operation through async applied/failed. Export records queued and selected/cancelled first. Closing Diagnostics discards a pending picker. Export snapshots the source before its own applied record. |
| Device Check stage Yes/No including focused Enter/Space, close while idle/running, Start over or timeout restart, Copy, Save, Save report and restart | `device_check` UI intents for `consent`, `close`, `restart`, `copy_report`, `save_report`. Consent/stage/queued close-or-restart use the stage operation. Report save and selected/cancelled/discarded/failed/applied outcomes use a dedicated operation with the restart flag. A repeat or disabled press that never dispatches is silent. |
| Back up Variax, full Variax backup, PODxt backup, Try current tone, Play saved tone; Yes/No, folder result and Stop full backup | `device_check_aux` action with `open_consent` applied or blocked (invalid channel), then a separate explicit consent operation. Picker admission/result, stop request and worker child retain their existing typed correlation. Editing the channel textbox itself has no event. Its submitted action reports validation without echoing its contents. |
| Device Check embedded PODxt tools and generic deferred tab picker | `device_check_panel` delegates reads and controls to the PODxt editor. `PickerAction::Tab` routes selection/cancellation to its original editor. Family-owned pickers keep their own result records, including cancellation when the shell discards the result after the tab is removed. |
| Recording window and Quit prompt | `open_recording` records entry. The recorder emits TRACE with `control: "recording"` for route, clock and input choices, Inspect PODxt and Check external, Load WAV, Start/Feed/Stop/Cancel, Save WAV or AIFF, window close, and Keep/Save/Discard on Quit. A picker admission and its outcome share an operation. Quit decisions are children of the shell Quit. Payloads carry finite selections and outcomes. The recorder has no live stream. |

| Device and lifecycle entry point | Operation scope, evidence and gaps |
| --- | --- |
| Automatic initial and periodic snapshots, manual confirmed snapshot, Variax retry/driver recovery, identity and presence notices | `detect.rs` forwards the launch/inventory scope to the discovery service. Typed inventory, verification, route, retry/cause and detach decisions distinguish successful snapshots, failed reads, incomplete identity, retained watches and recovery. Device exchanges that the discovery service observes use its child. Passive inventory does no transport round trip. See `logging_manual_detect_cancel_does_not_schedule_a_scan_on_the_fake_source`, `mac_discovery_retries_at_cadence_until_the_two_identities_verify`, `mac_discovery_defers_for_a_busy_rig_and_stops_on_failed_cleanup`, and #324. |
| Automatic startup library, allowed/retried/cancelled downloads, connection observation sent to editors, and late attach/reuse | `connection_inventory.rs` supplies child traces for startup attempts and records typed admission, retry attempt/delay and reason. `mod.rs` supplies the connection observation scope to the editor. Family workers keep scoped route, logical exchanges, cancellation, checked return/release and result. Detach and verification loss have separate outcomes; reuse references an earlier fresh acquisition in the same log session. See the Build 591 regression and `startup_sync_queues_the_guitar_until_checked_release_while_independent_work_continues`. |
| G1 cached device recognition, G2 identity, G3 settings, and simulated change check | Stage start and completion share the consent operation. G1 recognition reads OS metadata and has no wire exchange. G2 records its single identity request, observed reply window and checked cleanup. G3 scopes the Variax and PODxt settings reads and transport boundaries under family children of the stage. | `device_check_stage_transport_follows_g2_and_g3_consent_without_extra_calls`, `variax_step_three_logs_existing_orphan_retry_read_timeout_and_checked_release`, and `device_check_quit_waits_and_keeps_worker_failure_from_checked_release`. |
| Device Check backups and tone checks, including read cancellation for full backup | `start_device_operation` calls `observe_device` in a child of consent. Available transport hooks carry request/reply, route, semantic timeout/retry and release. Open refusal before acquisition yields no release. Stop full backup uses the same worker ID. `device_check_auxiliary_actions_correlate_consent_picker_wire_and_release` compares exact bytes and simulated elapsed time with and without logging, including a failed checked release. |
| Unsaved changes on tab close and Quit | `shell_close_tab` child records identify each affected tab by its session-local number and family endpoint. Save, Discard and Cancel use typed dispositions. Discard decisions are accepted while the flow is open and applied or cancelled when the flow resolves. Save failure also emits an ERROR completion. The records contain no tab titles, names, paths or item text. | `shared_close_lists_tab_items_and_logs_failed_save_and_cancel_without_discarding`. |
| User cancellation of existing editor reads, connection loss and staged close/quit/device handoff | A family worker retains its own transport operation. Tab close and Quit record admission and terminal applied, cancelled or failed on the original shell operation. The shell records each checked Follow release result on a family child of the close operation and preserves the warning in the UI. A Quit queued during tab release keeps its own operation. | `shell_close_tab_and_queued_quit_correlate_each_checked_family_release_once`. |
| Recorder, screenshot, file operations and Help/Diagnostics | Recorder uses offline inputs only. Screenshot, geometry save, command-line initial file selection and log folder/file jobs use no device. Launcher records a fatal GUI launch failure without its error text. `--log-default-level` and `--version` exit before log startup or discovery. |

**Privacy review.** The shell emits fixed command, family/endpoint, input and
disposition values. Parent/causal IDs and route classes do not carry attachment
addresses. Stage, auxiliary, connection and transport serializers use closed
values, bounded channel/control facts, and elapsed time where supported.
Personal paths, channel text entry, log folder or export destination, device
strings, serials, names, free-form error text, XML, raw packets and raw presets
stay out of JSONL. Help and reports can display paths or details for the
local user. Review also covered the separately rendered diagnostics, clipboard
reports and exports, and the absence of an automatic upload path.

#336 covers the Recording, Device Check stage, shell close and picker paths
listed above. Some other shell commands have routing or call-site evidence
alone. Native observations and packaged acceptance remain part of #320.

### #320 acceptance map

“Offline verified” applies to named tests or fixtures. Native observations
and the release/profile requirements have their own status.

| #320 requirement from the issue and owner decisions | Status |
| --- | --- |
| Create a persistent local desktop session file under the platform-local data root, with platform/build/revision, timestamps and device family when applicable. Document the effective path. | Offline verified. Native default path and file creation pending on matching packages. |
| Use six explicit levels and their defined meanings. Enable TRACE and above for development and named TRACE builds, ERROR and above for public v1, including CRITICAL. Verify actual packages. | Filtering and package verification logic verified offline. Actual owner TRACE and public ERROR binaries for the acceptance revision require matching package evidence. |
| Bound JSONL size, writer queue and retained sessions. Report sink problems and dropped events, and keep the app responsive with an unwritable data location. | Offline verified, including protection of active sessions and explicit drop counts. Native degraded-path smoke pending. |
| Show current file, folder, active minimum level and sink status from Help → Diagnostics. Open the folder and export an explicit, asynchronous non-overwriting copy. Handle absent or unavailable sink, cancelled picker, success, collision and failure. | Offline verified for the listed cases. Default OS picker/file-manager integration and successful native folder open pending. |
| Keep raw preset and transport data, identifying text, personal names, paths, serial numbers and free-form errors out of records. Keep useful bounded control differences for 2A and existing consent and actionable diagnostics in the UI. Keep the log local. | Verified for the reviewed schema/producers and fake inputs. Native log spot-check pending. |
| Log actual buttons, switches and every emitted dial value change and distinguish requests, queue/coalescing, cancellation, blocking and applied effects. Repaints produce no action records. | Representative normal UI and scripted behavior verified offline. Recording actions and pickers are verified in #336. Per-control test gaps remain in the lane audits. |
| Observe existing operations only. Correlate UI intent and typed operations with build/session/operation IDs, route, family/channel, request/reply/timeout, verification, retries and checked cleanup. Exercise failures offline and verify unchanged device sequences. | Verified for supported scoped routes and tested failures. Native verification and remaining family audit findings stay open. |
| Record the structured reason and evidence for PODxt switch refusal and an unsynchronized 2A marker once #242 supplies the evidence. | Instrumentation verified offline for known refusal and uncertainty. The owner's unexplained marker and native clean path remain pending under #242 and #322. |
| Explain the Build 591 startup/reconnect path end to end and disambiguate same-process reuse from a cold restart. Account for Open editor progress dismissal and verify the fake path adds no traffic. | Reproduced and explained for the scripted path. Historical Build 591 lacked complete records. Capture the sequence or record its absence in current packaged hardware tests. |
| Accept matching packaged Linux and macOS builds with the owner before closing #320. | Pending Gatekeeper and owner. Keep #320 open. |

### Gatekeeper checklist for packaged Linux and macOS hardware tests

- [ ] Record the reviewed full SHA and build number after integrating the
  audit fixes and required dependent work. Use the unified local
  `--owner-delivery` command for the matching owner set. Retain the verified
  manifest, package names, targets, profiles, verification reports and
  checksums. Linux and macOS should be USB owner packages. Windows GNU
  delivery is separate offline evidence. A hosted run or publication uses
  its own approval.
- [ ] For the exact Linux executable and mounted DMG Workbench executable, use
  `--log-default-level` and require TRACE. Check both Mac slices with the
  compiled marker check in the packaging script. Confirm a corresponding
  public-profile build for the acceptance revision reports ERROR using the
  same artifact checks, including both macOS slices. Record artifact
  provenance and checksums for each profile on #320 and #343.
- [ ] Owner on each OS, launch the packaged desktop app with the rig
  disconnected from the app for the desktop smoke portion. Open
  Help → Diagnostics. Record platform and actual OS/architecture, build and
  revision, minimum level shown in Diagnostics (TRACE for owner, ERROR for
  public), and sink status. Use the owner TRACE package for the rig
  scenarios below. Check the native data location against the path table.
  Open the folder in the native file manager. Open the export picker,
  cancel once, export to a new file and
  attempt a collision. Verify the first file is preserved and the exported
  JSONL is readable. Check normal use with a temporary `--data-dir` whose
  `logs` entry is a regular file and confirm Diagnostics reports an
  unavailable sink. Keep test locations and original logs private.
- [ ] Owner on each USB platform, perform only the approved read/connection and
  recall scenarios for #310, #320 and #242 (macOS #322). Use a normal startup
  with PODxt still present and the Variax available, then exercise the
  approved Variax verification loss/return scenario. Record visible progress,
  whether Open editor dismisses it or puts other work in the background,
  any changed channel/marker, and the approximate timeline. Where approved,
  test the clean normal sidebar 2A → 2B → 2A interval after a complete PODxt
  bank read. Correlate the stage with actual device channel and check the
  retained path shows the expected selection and confirmation without tone
  dumps or library reread. No additional device action is required solely
  to create a log event.
- [ ] After the first run, exit normally and launch the same package again.
  Retain both JSONL files for each OS. Verify one session ID per file and
  distinct session IDs across launches. Within a launch trace startup →
  route/identity → typed replies or timeout → retries if they occur →
  checked sweep/original preset return and release → verified publication.
  Inspect verification loss versus actual detach, Follow wait/resume if it
  applies, and any reuse linked by `caused_by` to the same-session fresh
  result. A cold launch must obtain its own fresh library. Compare to the
  Build 591 fixture and record a missing reproduction separately from a
  missing record. Review release failure evidence if observed.
- [ ] Check operation and parent IDs, severity, timestamps, bounded payloads,
  and `queue_overflow` counts. Flag lost INFO/WARN/ERROR/CRITICAL records or
  gaps that prevent explaining the owner TRACE timeline. The public log
  records ERROR and CRITICAL, including an ERROR overflow summary when the
  queue drops records and the file has room. Spot-check that paths,
  device names or serials, tone names, free-form errors and raw payloads are
  absent from the log. Export is a snapshot, so its completion appears in
  the live source after the copy. Record log findings and preserve non-rebuildable private evidence locally under
  `backups/evidence/issue-NNN/<topic>/`; do not retain raw logs there once their
  findings are recorded. Record the accepted revision, result for
  each OS/profile and any remaining criteria on #320 before closure.

### Lane 5 audit (#333)

Reviewed Rig Check, the Variax device-family entry points, and the tracked
`tools/` device commands from `bd36664371d6c21b653f4ee3ea270c2497ca92c4`.
PODxt catalogue procedures belong to Lane 2 under #331. The shared Rig Check
runner, mixed-family recovery and guard, and the standalone tools are listed
here where they cross that boundary.

#### Wizard and terminal decisions

Explicit run decisions use the typed `rig_check` `decision` event at INFO
with prompt and choice. The phase, step and operation identify where the
answer was handled. History and presentation use TRACE. Local `control`
events use fixed control and disposition values. Explicit mode selection,
Resume and Start fresh use INFO. A Start new click that opens the mode
selector uses TRACE. Controls carry only a mode, preview visibility or
catalogue ID when applicable. Selector and file-copy admission and completion share a child
operation for that invocation. Local window activity has its own operation
across attempts in the same window. The navigation choice identifies the
target catalogue result when one is selected in the sidebar.

| Surface and routes | Record or gap |
| --- | --- |
| Start new, Practice, Real rig / This Mac / This computer | `start_new` accepted with launch mode when supplied, or `mode` accepted for the explicit choice. Runner `run_started` records the resulting mode. |
| Open last report, Choose report, Browse Application Support | `open_last_report`, `choose_report`, `browse_legacy_reports`. Accepted on invocation, applied for a valid resume plan, failed for an incompatible or unreadable report, cancelled for a dismissed picker. |
| Launch Preview report / Hide report, Resume | `preview_report` records visibility and applied or failed. `resume_report` accepted with target and mode. Runner records revalidation, resume admission and results. |
| Startup, evidence, or recovery notice, Quit or Accept and continue | `start`, `evidence` or `resume` with accept or decline. Quit has default focus. Terminal accepts A/Accept; other input declines. |
| Run/Start, Skip, Stop the run and equivalent R/S/Q shortcuts; default Enter skips. Terminal also accepts the printed words. | `stage` with run, skip or stop. The runner logs admission, refusal, completion and cancellation as applicable. |
| Typed save confirmation, Save or Skip; terminal exact phrase or blank | `save` with accept, mismatch or skip for values returned to the save procedure. The GUI disables Save for a mismatched phrase. |
| Guided OK/Skip/Stop; Continue during watch, running Stop and +10 seconds; terminal guided controls | `guided_ready` run/skip/stop, `guided_advance` continue/extend, `stop` stop; runner cancellation is a separate event. |
| No Variax / Try again, and guided action not seen Try again / Skip / Stop | `cable_connected` decline/accept; `guided_retry` repeat/skip/stop, with subsequent family retry and stage outcome where applicable. Terminal uses the printed responses. |
| Listening Yes, No or Not sure; terminal aliases and optional note | `listen` with yes/no/not_sure. Note stays in the report path. |
| Result Continue/Stop/Repeat this step, or Try again after a retryable save preflight; terminal C/Q/R and aliases | `result` with continue, stop or repeat. New catalogue attempt and operation on repeat. |
| Different opens evidence entry; Record difference click or Enter; Cancel. Terminal D/Different, exact text, or blank/EOF. | `report_difference` accepted or cancelled on the editor route, and `result/different` on submission. Only the private report receives the typed text. |
| Back button or Backspace, terminal B/Back; choose a previous or current sidebar result; Return to current step or C, terminal C/Continue/Return or Enter | `history/back` on the current attempt, `review_result` applied with selected catalogue ID, `return_to_current_step` applied. Tab navigation and focused Enter/Space act through the same buttons. |
| Run skipped check, Keep it skipped, Open check card, and explicit Run/Start on the recovery card | `open_skipped_check` with accepted, applied or cancelled. `run_skipped_check` with accepted and the outcome under the selected catalogue step. The terminal uses the same records. The saved report carries preflight refusal text. |
| Blocked resume Open source report or Start fresh after verified release; open/hide attempt report when release could not be verified | `open_source_report` accepted plus applied/failed; `start_fresh` accepted; `preview_report` applied with visibility. |
| Summary Preview results / Hide results and Save report; terminal copy uses path or Enter to skip | `preview_report` with visibility; `save_report` accepted, then applied, failed or cancelled under the same operation. Save keeps the original on a destination collision. |
| Window close or terminal EOF during a pending prompt, or window close before the run starts | INFO `prompt_interrupted` with a fixed prompt and `window_closed`, `terminal_eof` or `terminal_input_error`. The existing safe fallback still determines the report and runner outcome. |

Show/Hide technical details records TRACE `technical_details` with a
visibility boolean on the local wizard operation. Scrolling, focus and
hover produce no events. The confirmation and evidence text edits are
private drafting fields. Their submitted decision or cancellation is recorded
with no typed text, counts, key text or clipboard contents. Repaints and
disabled widgets do not invoke these actions. Command-line mode selection is
reflected in `run_started`. The report output directory, local engine folder
and evidence destination stay outside the session log. Catalogue, mockup and
offline audio comparisons do not start a device run.

#### Device operation entry points

Family APIs receive a caller-owned `Session`; its closed protocol
observations flow into the caller's operation and don't allocate a second
app-level scope. Rig Check installs `observe_device` on the same thread in
`diagnostics::device`, including the child scopes for the Variax session,
claim and checked release. Type and route come from the closed enums. Native
release belongs to the link owner, and the family records protocol cleanup
such as Session Off, Bridge Off and DSP restore. The tests below identify
whether the evidence is a diagnostic assertion or a protocol fixture.

| Entry points | Record, scope or gap |
| --- | --- |
| Rig Check 0.2 direct inventory, 0.2/1.1 OS USB inventory and 8.1 audio inventory | Direct inventory has a route-bearing `boundary/inventory` child and correlated catalogue result. OS inventory uses the catalogue operation and result. These are passive inventories with no send, wait, claim or release. 8.2–8.5 have no stream implementation. |
| Rig Check 1.2 `open_and_release`; `claim_variax`, `checked_variax_release`, `checked_direct_release`, port cleanup | Typed claim/reuse and release boundaries, route and outcome. Descriptor release is checked on the existing exits. |
| Rig Check 3.1–3.5 identity, settings, full buffer, sweep and single selected preset | `with_variax` / `with_variax_progress` observe identity attempt, reply, retry, timeout, selection, settings spans, library sweep and verified return. Runner observes cancellation and final outcome. |
| Rig Check 3.7 firmware evidence | Same Variax child scope for identity, settings, firmware program spans and checked cleanup. Practice uses recorded replay. Report evidence may contain bytes. Session log carries category and bounded stage outcomes. |
| Rig Check 4.2–4.5 own bytes, model audition, trim and tuning edit | Scoped full/difference upload, readback and restoration under the step. Listening answers and report comparisons remain distinguishable. |
| Rig Check 5.1, 5.3, 5.4 own-byte store, edit-and-restore, Sync | Scoped identity preflight, reopened preflight if already allowed by the procedure, selected-slot read, upload, acknowledge/timeout, verification and return. Existing silent-timeout stop and no retransmission. |
| Rig Check 6.1 VDI disconnect/reconnect and 7.1–7.2 guided selector and knobs | Scoped Follow setup, observed events, selector verification/readback and return; cancellation and bounded listen/identity fallback. |
| Rig Check 6.2 guard, continuation revalidation, pending recovery restore and cleanup-only exits | Runner resume/revalidation/recovery/cleanup phases contain scoped Variax identity, compare, restore and checked release. PODxt halves use the #331 shared PODxt wrapper; on the audit base they only had the runner context. |
| Family identity/settings/bank names and low-level listen/bridge; `procedures::{identify, identify_reported, identify_for_save_preflight, identify_after_save_preflight_reopen, read_settings, read_settings_checked}` | Scoped transport and typed family identity, incomplete/orphan/no reply, retries and supported-identity check; matched metadata and bank-name replies; session and bridge events. Callers own the link. |
| Family `read_buffer`, `read_unmodified`, `return_to_preset`, `span_read::{read_spans, read_selected_spans, read_active_spans, read_span}` | Family span and selection observations including attempts, retry, timeout, cancellation before a next span or resend, returned image check and cleanup. |
| First-launch library backup (#512) | `startup_offer`, `startup_selection` (selected boolean), `reveal_backup_folder` (queued and terminal outcome) and `startup_choice` use the typed Device Check backup action with the family endpoint. Back up shares the operation with the picker and backup worker. Skip records cancellation. Paths stay out of this event. |
| Full Variax backup bank-name check ([#461](https://github.com/guirossibrum/VariaxWorkbench/issues/461)) | The two name reads use the existing typed bank-read events. The comparison logs the addressed preset index and a reply outcome or WARN failure with `ReadbackMismatch`. Name bytes stay private. |
| Family `backup::{read_full_library, read_full_library_in_session, refresh_library}`, `read_library` and both sweep variants | Metadata/settings and bank-name totals, complete/partial results, selection, match ambiguity and checked return, protocol cleanup. Native descriptor release uses the enclosing owner. |
| Family `backup::provenance::capture_library` | `Operation::capture_variax_library` correlates the adapter open, checked starting and returned positions, attachment continuity, sweep, checked release and late cancellation under a Variax child operation. The adapter points identify the failing phase. The API still has only fake attachment implementations in this tree. |
| Family `follow`, `follow_reporting_cleanup`, `follow_reporting_preflight`, `follow_window`, `follow_action` | Typed setup/listen, blocked route, classified events, discard, disconnect, cancel and protocol cleanup. App workers own any descriptor/retained input release. |
| Family `procedures::{send_buffer, send_buffer_verified, store_verified, store_once, store_once_observing, store_and_reload, store_and_reload_observing}`; `write::{audition, edit, store, store_checked, store_observing_commit, rename_bank}` | Transaction scope from calling worker; upload or difference, DSP/session release, store/rename acknowledgement, silence or rejection, verified readback for checked variants. Some caller-local exits aggregate as failed/stopped rather than a family cancellation subevent. |
| Family `slot_read::read_slots`, `firmware_read::read_current_program` and offline `replay_current_program` | Scoped slot request/reply, timeout and typed cancellation with cleanup when a caller installs an observer. Owner slot probe has no app scope. Firmware read has a Rig Check worker scope; offline replay reads local evidence only. |
| Family `string_levels::{read_ram, with_temporary_edit}` and `Edit` set/restore/request_store | Editor worker scope; RAM response, verification, restore and single store-send result. The family doesn't assert a received store acknowledgement for that request. User level data stays out of the session log. |
| Family Linux driver `check` / `restore` | Runs under the native USB checked open/release or passive binding caller. The final checked release is observed; individual binding samples, reattach attempts and delays are only in existing diagnostic text. |

#### Standalone owner tools

These are separate binaries or scripts. They currently use private captures,
stdout or local report logs. They have no Workbench session-log operation
scope, even when they call the same observable family API. Existing raw
captures are protocol evidence and can contain names, byte payloads, paths,
attachment identifiers and errors. Keep that evidence local. The standalone
`variax-probe` and `reso5-test` owner tools are outside the packaged logging
scope of #320. Their private captures remain available for hardware test procedures.

| Entry points and decisions | Current record and missing evidence |
| --- | --- |
| `variax-probe variax identity/read/listen/library`, including library sweep and return | Private `Capture` plans, replies and library files. No JSONL command admission, route, retry, timeout, cancellation or finish correlation. Parser and shared Variax protocol tests. #333 Lane 5. |
| `variax-probe podxt read/listen/library/packs/status/tuner`, `channel`/`channel-test` and optional expected start/return, `stomp-test`/`live-test` including `run-live-test` and its `--print` route | Private `Capture` plans, replies, comparisons, and action/undo results; `--print` is offline. No operation records or complete per-command tool fixtures. Parser and shared PODxt tests for sends, verification and cleanup. #333 Lane 5 with PODxt family owner. |
| `variax-probe podxt release-variax-control`, `linked-variax-model-test`, `run-linked-recall` and its lock path | Private reason and captures. Linked recall invokes distinct probe subprocesses, compares captures, and traps early termination to attempt an existing return. Missing cross-command correlation and scripted entry-point logging evidence. `plan-linked-recall` emits text only. Parser and family commands have offline tests. #333 Lane 5 with Lane 1 for the lock path. |
| `variax-probe podxt variax-notices` and `passive-ingress-probe observe` | Existing separate raw-MIDI and USB notices, signal/lease-yield branches and checked release in private output. No shared scope or typed standalone sink. `exact_sequence_and_single_orphan_tail_resend`, `cancellation_and_errors_send_both_off_messages_before_release`, `decoded_routes_overlap_and_cancel_with_the_waiter_pending_through_both_releases`, `protocol_driver_and_alsa_failures_remain_visible_and_all_cleanup_is_attempted`. #333 Lane 5 with Lane 1 for ingress and lease. |
| `podxt-recall-evidence --owner-run` on Linux or macOS | Stdout route, state, comparisons and checked finish. No Workbench scope. Shared scripted family readback and native route components. #333 Lane 5 with PODxt and transport owners. |
| `variax-reso5-test` stage-1/stage-2, full-read, slot-read | `--check` preflight is offline. Live stages use typed confirmation and trace files with raw transport, claim, result and cleanup text. Missing bounded operation and release record. `both_stages_use_the_original_full_edit_sequence_and_read_back`, `interrupted_transfer_terminates_sysex_and_attempts_all_cleanup`, full-read and slot-read procedure scripts. #333 Lane 5. |
| `variax-reso5-test` store ladder, any-selection, diff-listen and listen-list | Private trace of typed confirmations, Enter/play and return decisions, cancel, acknowledgement or timeout, verification and cleanup. No structured scope spanning these decisions. Store and selection fake suites, including `refuses_unconfirmed_write_without_upload_and_switches_back_after_cancelled_upload`. #333 Lane 5. |
| `tools/podxt-macos-coexistence.rs` | Offline model of a transport, including selection/approval, open, preflight, optional activation, checked close and publication. No native executable device entry point here. `read_only_fresh_zero_closes_without_activation`, `host_refusal_is_once_and_close_failure_is_kept`, `accepted_activation_with_close_error_stops_before_observation`. |

#337 completes the targeted Rig Check UI assertions from #333.
Native picker and packaged verification remain part of #320 owner acceptance. Shared Linux driver classification remains tracked under #324. Session serialization uses typed dispositions, catalogue IDs,
booleans, route and protocol enums. No report name, path, serial, raw
payload, confirmation phrase, answer or free-form error crosses the log
boundary. The existing reports and probe captures have their own formats.

INFO uses capacity reserved from TRACE and DEBUG traffic. The queue can
still fill with higher-severity traffic, and the public ERROR threshold
excludes INFO. The paused-writer fixture checks that stage Run, Skip, Stop,
result Continue, consent, recovery, save, listening and guided responses
survive TRACE saturation.


## Variax editor submission and held state

A Variax control gesture and its send share an operation ID. The editor records
admission, queue and dispatch. A `live_submit` record identifies a blocked
attachment, unsupported route, unavailable holder, unrecorded backup,
incompatible coefficient profile or another local preparation failure. A submitted command runs inside the existing
interface-1 session. `executing` marks when that session has taken the
command. The transport records show which MIDI operations reached the link
and their results. Saved preset selection publishes after its Program Change.

The `variax_editor_session` connection stage brackets the interval when the
holder accepts commands. The Follow operation also records relay on and off,
Variax session on and off, DSP overload notices when received, and checked
native release. These records can establish the session state around an
owner-reported sound change. An outgoing success records the host write and
does not measure guitar audio.

The Build 736 capture with the reported silence records local edits before
the Live opt-in and no subsequent model edits at its toggle events. The toggle
only set a local flag and marked the current model as seen. The timed check
and Follow competed for interface 1. That refusal identifies the timed check.
The editor used a separate in-process submission path. With Live disabled,
control gestures stopped before the dispatch queue in either Follow state.
With Live enabled, Build 736's Linux and macOS owner USB reports identify
`portable-math`. That build required `host-std-v1` and refused model, shift
and tuning-enable sends at local preparation. Fake transport reproduced the
refusal with Follow in either state. The owner approved both profiles in
[#422](https://github.com/guirossibrum/VariaxWorkbench/issues/422). Each
rendered working-buffer send now records a `rendered_send` action with
`math_profile` on the same operation as its transport records. CC 79 and saved preset Program Change do not render a program.
The traces lack a matching later tone gesture and submit result, so the
specific stopping point of any later owner tone attempt remains unknown.
The earlier code also suppressed missing or reconnecting holder errors.

Workbench 1.75 sends relay enable, then `EnableVariaxMIDI` sends `2A 01`
and waits 100 ms. Workbench also enables DSP explicitly before disabling the
relay in `OnClose`. The held Rust session uses the same enable messages, with
the checked route's relay settle, and releases with `2A 00` and relay off.
Ordinary Follow and live editing do not send a DSP bypass. Library Refresh
and Sync have separate DSP cleanup, and tuning transitions include a
temporary muted program followed by the final program. The Build 736 capture
has no live program sends to support a failed tuning transition as the cause.
The owner's retry did not reproduce the silence. Its cause remains unexplained.

## Build 591 paired shell regression

The Linux all-features headless fixture runs Workbench's normal shell with
scripted PODxt and Variax links. The two-process regression reads each process's JSONL from
the same data directory. Each launch must start its own session and acquire a
fresh library. Within a launch, the regression requires one startup operation,
distinct child attempts, two incomplete preflight retries with reasons, a
checked preset return and release before publication, verification loss,
Follow waiting and resuming on recheck, a real detach in the fixture, and
verified RAM reuse linked to the original fetch. It checks release when
another action takes the rig and refuses protected-severity drops. Assertion
diagnostics name the #324 discovery and #327 editor producers responsible for
the records.

## Build 691 evidence

Build 691 contained 7,802 records, including 16 orphan-quiet observations
split equally across transport waits and Variax family summaries. Those layers
can describe the same exchange. Both ERROR records were Variax family
observations. Their enclosed reasons represented identity cancellation and
a preflight read failure. The later publication cancellation had no typed
cause. The connection and transport timeline could show when a worker
opened a link or yielded. It could only suggest which owner blocked it.
The PODxt switch polls gave timing with no phase label. Connection-card
status required separate visual evidence. These are aggregate observations
from the private run.

## Integration points

- **#384**. The shell binds the admitted sync card to its operation with
  `Connections::observe_sync_status`. At the scheduling boundary write
  `route_use` when ownership is contested, acquired, yielded or released.
  Name the observed holder, if available, and record elapsed wait and a
  refusal reason when admission fails. Use `timed_check` for both the check
  purpose and its verified, unverified, skipped or cancelled outcome.
  Use `connection_caused_by` with `Interrupted` for scheduler supersession,
  `connection_recovered` when that interrupted work is verified, and
  `connection_reason` with `Failed` for a terminal decision. Exercise
  overlapping work with fake workers and assert both visible card and log order.
- **#386**. The approved normal selection sends one Program Change before
  showing the cached tone. The operation records the send and optional
  matching echoes; it does not perform the historical drain, settle or
  post-verification waits. Separate checked procedures retain their own waits.
  See the [channel switch audit](../research/podxt-channel-switch-audit.md).
