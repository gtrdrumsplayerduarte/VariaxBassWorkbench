# Original editor file transitions

[#401](https://github.com/guirossibrum/VariaxWorkbench/issues/401) covers
[S01–S04 and S08](original-parity-history.md#shared-file-librarian-and-lifecycle-actions).
The source trace applies to Line 6 Edit 3.06 on PODxt Live and Variax
Workbench 1.75 on Variax 300/600. Device behavior below is from static
inspection. The fixture checks use headless original file codecs and a
recording transmitter.

For Line 6 Edit 3.06 on Windows and macOS, `L6Editor.AskSave` identifies a
named file or asks to save an untitled tone to disk. `L6Dialog.ConfirmDialog.Init` places Cancel,
No, then Yes from left to right. The shared #342 close flow uses the matching
Keep editing, Discard, and Save actions in that order; #401 retains drafts
after failed saves.

| Audit | Original action and order | Workbench coverage or gap |
| --- | --- | --- |
| S01 | `L6Librarian.OpenFile` checks the current path, then reads the file type. `L6EditorApp.OnLibrarianApproveFileToOpen` treats reopening the current file as a request to show the editor. A bundle opens its browser. An individual patch goes through compatibility and then `OnLoadFilePatch`. A translated file loses its source path, so a later Save asks for a destination. Unsupported format and incompatible target follow separate error paths. | Both editors validate a selected candidate before AskSave and skip an already-open named model or tone. PODxt, PODxt Pro, and GuitarPort tone data follow the data-compatible import path to PODxt Live. An imported tone retains its original file on disk and opens as an untitled draft. The #241 Variax flow opens in the same tab and parks its library separately. |
| S01, P06, V04 | `L6BundleBrowser.Edit` and `Preview` choose the same one patch and differ in whether the editor is brought forward. `L6Librarian.OpenPatch` hands a browser patch to `OnLoadFilePatch` and a device patch to `OnLoadDevicePatch`. Successful file/bundle selection installs the patch, sends its connected working buffer, then updates controls. Device selection follows the synchronized/unsynchronized decision in P01/V01. | PODxt Locker Preview is a passive preview, and Edit opens a local stage. Variax `adopt_opened_document` changes the local file state. Audition admission and Preview/Edit behavior still need editor integration. The #241 placement operation stays separate. |
| S03, P06, V04 | `L6EditorApp.NewPatch` clones `L6Device.GetDefaultPatch` and goes through `SetCurrentPatch` as a clean, untitled patch. Successful connected selection auditions it. `L6Device.CreateDefaultBundle` supplies the fixed topology. | The Workbench Variax file constructor agrees with the original model name, target, version and all six model records, including parameter type and bits. The current Variax New requests a destination up front. PODxt New constructs a local file tone; its 128 encoded controller bytes match the original starter comparison, including hidden pre-delay 64 and legacy Variax family 0 with model Don't Control. [Evidence](https://github.com/guirossibrum/VariaxWorkbench/issues/29#issuecomment-7494134578). |
| S02 | `L6Librarian.SaveCurrentPatch` suggests the patch name for an untitled Save or Save As. With a source file, `MaybeAskRenameFileToMatchPatch` compares the current patch name and basename. When enabled, a mismatch offers Rename, Keep name and Cancel. The rename selects a destination based on the patch name. After successful explicit Save/Save As, `L6Editor.AbandonBundle` detaches a device/browser patch with the edit-buffer send suppressed. | #241 keeps Variax same-file atomic Save. Both file editors offer Rename, Keep name, and Cancel for a mismatched source basename. Rename publishes a new file and adopts that path. Keep name saves atomically to the eligible source. Save As suggests the current patch name and can atomically replace an eligible model or preset after confirmation under #633. Library destinations require a fresh filename. The existing library copy actions stay in the librarian. |
| S02, S08 | `L6Editor.AskSave` prompts only when the dirty patch has a source file or is untitled. The ordinary device and browser modes track their own Sync or library changes. Yes calls `OnEditorSaveChangesToCurrentPatch`, No allows the change, and Cancel rejects it. Cancelling the destination for an untitled Yes rejects the change. The original named-file callback reports an I/O failure but still returns success. Explicit Save and untitled AskSave return failure when the writer fails. | Under the #401 owner decision, both editors abort after a failed Yes, retain the dirty draft, and report that the changes were not saved. The shared policy point is `continue_after_failed_named_ask_save`. Quit checks unsynchronized device items separately. Dirty file libraries use a bundle-close prompt. The #342 shell defers discard until the shared close is approved. |
| S08, P01, V01 | `L6Editor.SetCurrentPatch` calls the family preselection hook before AskSave. If AskSave rejects the transition, it retains the current patch and file. On the paths for which the original did not request a device selection send, it calls `SendEditBuffer` on the old patch. An explicit selection that has yet to send does not replay it. `L6EditorApp.OnEditorClosed` calls AskSave without a replay. | Variax and PODxt file replacement Cancel currently preserve the local draft. Applying the original distinction to working-buffer replay belongs in the editor paths with first-run owner switches. #388 owns the Variax explicit preset selection send. |
| S04 | `L6Editor.CopyCurrentPatchToClipboard` is local. Paste and swap-buffer application use `L6PatchManager.SetCurrentPatchData` and `L6Patch.CopyModelDataFrom`: the destination keeps its identity and file metadata, the model data is cloned, and a device position is marked unsynchronized. A connected application sends the working buffer with no AskSave or stored write. The swap buffer is separate from the clipboard. The first Swap only seeds the buffer. | Both file stages have current-patch Copy/Paste and individual Swap Buffer directions. They preserve destination metadata. The Variax #205 slot Paste remains a separate librarian operation. #393 owns connected PODxt Swap. #402 owns bulk export and library transfers, including the remainder of `SaveSelectedPatches`. |

## Bass PODxt Live translation (#605)

Line 6 Edit 3.06's `L6SharcToneModelSubstitution.TranslateBassXTToGuitarXT`
substitutes the no-amp and no-cab IDs, adjusts selected stomp and modulation
parameters, separates the combined delay/reverb, replaces the bass EQ with
neutral guitar EQ and reverses the volume mix. Its optional warning appears
before the save-or-discard decision. The translated patch becomes an untitled
PODxt Live draft; the source stays unchanged. For a selected Bass collection
member, an optional collection-preservation warning precedes the translation
warning; both can be suppressed independently ([#608](https://github.com/guirossibrum/VariaxWorkbench/issues/608)). Synthetic offline fixtures cover
the reverb and delay branches, refusal of Variax and unknown targets, and the
warning's ordering. The earlier general version-dependent `L6TonePatcher`
repairs are not implemented here and remain tracked by [#606](https://github.com/guirossibrum/VariaxWorkbench/issues/606).

## Shipped controls

Both builds install `L6EditorApp.AppMenuBar` with its editor branch enabled.
That branch contains Save, Save As, Copy All Settings, Paste All Settings,
and the three Swap Buffer actions. The same menu installs New and Open for
both editor and librarian. `L6BundleBrowser` exposes Edit and Load for a
compatible single selection through its button and popup enable checks.
`L6Librarian.MaybeAskRenameFileToMatchPatch` defaults to asking.

The device-store prompt inside `L6Editor._OnSetCurrentPatch` is unreachable
in both shipped builds. The private discard-on-patch-change switch initializes
to false and has no setter or assignment that enables it. The force-mark
translated option used by `L6TonePatcher.TranslatePatch` also defaults to
false in both builds. The additional translation fallback for Bass PODxt
destinations in `L6ToneCompatibilityFilter.CanTranslate` is disabled as well.
Ordinary compatibility and translation still have their own enabled routes.
The library browser `L6BundleBrowser.AskClose` belongs to #402. The
`closeedit` handler in `L6EditorApp.OnAction` hides the editor without calling
AskSave. The shipped Windows and macOS menus have no binding to that handler.

## Save-failure audit

The independent second opinion confirmed the same behaviour in the Windows
and macOS versions of both original editors. A failed write after Yes for a
file-backed patch displays an I/O error and returns success to the caller.
`L6Editor.SetCurrentPatch` then clears the dirty state and replaces the patch.
A device Program Change can reach this path through
`L6Editor.OnMIDIPatchChange`. Quit exits. `L6EditorApp.OnEditorClosed` clears
the filename and dirty mark and hides the editor, so the edits can remain in
memory until the next switch or Quit drops them without warning.

An untitled patch save failure aborts the action. A failed
`L6BundleBrowser.AskClose` Save keeps the browser open. The original writer
can still leave the target missing, empty or partial. The separate
`L6EditorApp.OnAction` hide command skips AskSave, and Quit warns separately
about modified device tones. The owner approved retaining dirty edits and
aborting a failed transition with an explicit error, and reaffirmed
temporary-file publication for saves.
[Approved deviations](../original-parity-audit.md#approved-deviations-from-the-originals)
· [#401 owner decision](https://github.com/guirossibrum/VariaxWorkbench/issues/401#issuecomment-7258183166)

## Offline reference checks

`tests/integration/editor_file_original.rs` contains opt-in tests. The Workbench check
takes the extracted default model in `VARIAX_ORIGINAL_DEFAULT_MODEL` and the
output from `InspectPreset` in `VARIAX_DEFAULT_JAVA_SUMMARY`. To verify that
Java can open the Rust-generated default, supply a fresh
`VARIAX_GENERATED_DEFAULT_MODEL` output and run `InspectPreset` on it as well.
The PODxt check takes the output of `VerifyPodxtLocker defaults` in
`PODXT_DEFAULT_JAVA_CONTROLLERS`. Both inputs come from local, ignored
extractions. The PODxt test asserts the currently observed differences so
its reference can be rerun during the follow-up. The import test takes the
original PODxt default in `PODXT_ORIGINAL_DEFAULT_TONE` and checks the target
and preservation of the vendor source. The existing Tone Locker
reference covers native generated bundles in both directions.

## Saved PODxt Live tone edit matrix (#33)

The scope is the individual saved `FORM/L6PA` tone through `podxt edit`.
The original file transitions above trace `L6Librarian.OpenFile` and
`SaveCurrentPatch`. The [selector source trace](pod-model-selection-contract.md#what-the-supplied-line6edit-source-establishes)
identifies `L6PODxtParamMap`, the selector branch in `L6SharcToneParamMap.SetParam`,
and the existing AMP model's `L6Model.SetID` call. The direct selector leaves
stored in-memory PARMs in place. The connected editor's pack substitution and
merge are separate paths.

The v1 inventory is pinned to `3ce92027699d8ac2c03815a6e43f28414d370739`
(`tests/integration/podxt_offline_cli.rs` blob `1982702209700c5329b55685c4a64c14b4ec6884`).
Eight distinct individual-tone edits cover one combined AMP, tempo, name and
author edit, EQ reset with and without confirmation, a volume pedal edit,
non-finite tempo, one pack-gated AMP choice and two unavailable parameter
rows. The existing pre-open cancellation with a missing source, library and
bundle operations, interactive editor sessions and in-memory unit tests remain
outside this inventory. The comparison key uses the exact source bytes,
ordered edit options and output occupancy. Temporary paths and the
compatibility-only `--keep-amp-settings` and `--load-amp-defaults` flags add no
cases; neither changes offline file edits.

| Saved-tone CLI cases | Accepted | Refused |
| --- | ---: | ---: |
| Replayed v1 baseline | 3 | 5 |
| Four model choices × five Drive/Bass pairs, including 0 and 100 | 20 | 0 |
| Model-only edits, including same-id, No Amp and pack-authorized choice | 6 | 0 |
| Parameter edits before selecting a different amp | 2 | 0 |
| Below or above the control bounds, NaN or infinity after an allowed choice | 0 | 8 |
| Unlisted or unadmitted model IDs and unrelated pack masks | 0 | 6 |
| Unsupported control, numeric/choice misuse and occupied output | 0 | 4 |
| Total | 31 | 23 |

The 54 distinct inputs are 6.75 times the baseline. The expected-byte helper
walks synthetic IFF records independently of the writer. The new accepted
cases change only the selected AMP MINF model-id word and the specified
float PARM words. This checks whole-file preservation of the unrelated model
data, name, Unicode author, notes, MINF reserved bytes and unknown odd chunk
and its nonzero pad. The refusal cases preserve the source and leave an
absent output absent or an occupied output unchanged. These properties
describe the Rust file-edit contract.

```sh
cargo test --offline --locked --all-features --test integration podxt_offline_cli::saved_tone_cli_edit_matrix -- --nocapture
```

### Original file-only comparison

`scripts/VerifyPodxtPresetEdit.java` calls the retained 3.06
`L6PatchUtils.LoadPatch`, `L6PODxtParamMap` and `L6IFFUtils.SaveFile` with
synthetic inputs. It constructs no editor, device or MIDI sender. The
original reader loaded the two Rust outputs and the original's reserialized
copies. The model, Drive, Bass, name, author and notes agreed for
`00020014 / 0.25 / 0.75` and `00020005 / 0.75 / 0.25`.

The original writer reordered model records and added `IAMP` and `IDAT`
tags in both samples. In the second, Java changed AMP MINF reserved bytes
`54 7a` to `00 00`, while the Rust CLI preserved them. In a separate source
with an otherwise stock MINF and appended odd-length `JUNK` with a nonzero
pad, the original reader raised `EOFException` before the edit. Rust opened
and saved that source with the opaque bytes intact. These are reproduced
serializer and reader differences. The original comparison establishes
selected field semantics for the two readable samples. Byte preservation
and refusal atomicity are evaluated by the Rust tests.

To repeat the first comparison using the local ignored class extraction,
set `classes` to its `embedded-zip`, `jdk` to the JDK `bin`, `cli` to the
built CLI and `out` to a new private directory:

```sh
"$cli" podxt new-tone "$out/initial.l6t" "Boundary Tone"
"$cli" podxt edit "$out/initial.l6t" "$out/source.l6t" \
  --metadata author "Fixture Author" --metadata notes "Keep this note"
"$cli" podxt edit "$out/source.l6t" "$out/rust.l6t" \
  --choice AMP_MODEL 0x20014 --set DRIVE 25 --set BASS 75
"$jdk/javac" -cp "$classes" -d "$out" scripts/VerifyPodxtPresetEdit.java
"$jdk/java" -Djava.awt.headless=true -cp "$out:$classes" VerifyPodxtPresetEdit \
  "$out/source.l6t" "$out/rust.l6t" "$out/java.l6t" 20014 0.25 0.75
```
