# Spider V30 tab design

Design for [#623](https://github.com/guirossibrum/VariaxWorkbench/issues/623),
using the #476 method. No family code is added here. Row-by-row parity is
the [audit](../research/spider-v30-parity-audit.md). The feature matrix stays
on the [tab plan](../research/spider-v30-tab-plan.md).

## Evidence

Pinned input 6 is `Spider V Remote 2.01 Installer.exe`, SHA-256
`1f8291548abbd72ba73322e8d8916fdc8083badc2dc15d49933a87c4dc17a613`
([inventory](../research/spider-v30-inventory.md)). The managed UI is
`Spider V Remote.exe`, SHA-256
`5e708108639106bf422c77931a2b98a7b3687c64ae512ac27e92533ca57fc0d5`,
which matches the inventory. Regions and prompts below are type names,
resource names and UTF-16 strings in that executable. That is static
evidence of the Windows UI. It is not a measured layout and not device
behavior.

No XAML or BAML text was recovered, so the rectangles are a reading order,
not pixel positions. The macOS installer (input 7) was not unpacked in this
pass. Its compiled storyboards stay unverified. Where the
[tab plan](../research/spider-v30-tab-plan.md) already records a platform
difference, this page repeats it and does not add another.

Graph-slot ids in the same executable name Amp, Cab, FX1, FX2, FX3, Reverb,
Gate, EQ, Volume, Wah, Compressor, IR, a second IR, two mic models and
Crossover. The Parker seed used by both builds is product `0x220002`
(V120), so those ids are family static. V30 availability of IR, mic and
Crossover is unproven. FX8 and FX9 occur as strings and have no
`graphSlotEngineID`. Guitar body names such as Spank and Lester are in the
executable and are other-family assets, not V30 regions.

## Original window

![Original regions](../visual/spider-v30-original-layout.svg)

## Proposed tab

The proposed tab keeps those regions and fills them with components the app
already has. Account, CustomTone, cloud search and the impulse-response
librarian stay off the tab.

![Proposed tab](../visual/spider-v30-proposed.svg)

| Region | Original place | Existing component | Gap |
| --- | --- | --- | --- |
| Shell | `StyleableWindow`, title Spider V Remote | `src/app/shell/tabs.rs` | Register a Spider V30 tab. No product code in this issue. |
| Connection | Status text, including "No Connection!" | `src/app/shell/detect.rs` | Say so only after product `0x220000`. #542. |
| Tone bar | `ToneAndTempo`: name, Load/Save, tempo, tap, hide librarian | Editor chrome pattern in `src/app/shell/editor_chrome.rs` | Tempo and tap wait on #543. Hide librarian is local view state. |
| Librarian | `SpiderVLibrarian`, device presets and impulse responses | Row pattern in `src/families/podxt/file/bank/librarian.rs` | Device slots only. IR tab stays hidden. Count and side effects are #542. |
| Signal flow | Amp, Cab, FX1, FX2, FX3, Reverb, Gate, EQ, Volume, Wah | `src/shared/ui/controls.rs` `Selector` | Draw these ten separately. Compressor, IR, mic and Crossover wait on #543. |
| Editor | Model catalog, single and dual sliders, tweak | `src/shared/ui/controls.rs` | Which V30 models and ranges exist is #543. Send nothing until then. |
| Status | USB icon, connection text, Help, Options | `status_line` in `src/app/shell/mod.rs` | Help uses our text (#403). Do not ship the vendor legal page. |
| Progress | `ProgressView`, `TitledWaitScreen` | Modal pattern in `src/families/variax/editor/device_sync.rs` | Titles are static. Whether Cancel stops the amp is #542. |
| Preset info | `SpiderVPresetInfoWindow` | None | Fields include name, song, band and style. Required before CustomTone publish. Omit with cloud. |
| Options | `OptionsDialog` | Shell preferences | Dialog body was not recovered. Leave it off until the options are named. |

`Editor` names `switchToHorizontalLayout` and `switchToVerticalLayout`.
The vertical error string spells `switchToVerticallLayout`. Which mode
Remote opens on is unverified. The drawing shows one horizontal block row,
which matches the signal-flow resource names.

## Dialogs

Each row is a Windows string or type in input 6. Purpose is what the string
says. A prompt quoted here is that string, shortened only where the
executable splits it across two literals.

| Dialog | Purpose | Prompt |
| --- | --- | --- |
| Unsaved Changes | Block a load that would drop edits. Checkbox "Stop warning of unsaved changes". | "The active preset contains unsaved changes. Would you like to discard these changes and continue loading?" |
| Overwrite File | Confirm replacing a `.svl6p` on disk. Also "Overwrite Files". | "already exists. Would you like to continue and replace it?" |
| Preset Save Failure / Preset Load Failure | Report a disk save or load that did not finish. Success titles exist too. | "Failed to save preset. Please try again." / "Failed to load preset. Please try again." |
| Missing Preset Info | Block CustomTone publish until info is entered. | "The current preset cannot be published because the required preset info is missing." |
| Overwrite Device Preset | Confirm a slot replace. Plural form covers a highlighted group. Checkbox "Stop warning of librarian item overwrite". | "This operation will overwrite the preset in slot … Would you like to continue?" |
| Overwrite Impulse Responses | Same confirm for impulse responses. V30 availability unproven. | "This import operation will overwrite the highlighted Impulse Responses" |
| Copy | Warn that unsaved edits are not in the copy. | "The active preset will be copied, but it contains unsaved changes." |
| Paste | Discard live edits, or confirm an overwrite, before paste. | "To complete this paste operation, the active preset must be reloaded, and changes to it will be lost." |
| Reorder Presets | Same discard warning before a reorder. | "To complete this reordering operation, the active preset must be reloaded" |
| Backup | `BackupDialog`. Unsaved edits are left out of the backup. | "These changes will not be included in the backup. Would you like to continue and discard the changes?" |
| Restore | Progress title while restoring. Failure title "Device restore Failure". | "Restoring your" |
| Import limit | Refuse a selection over an unnamed maximum. | "presets were selected for import, which exceeds the maximum of" |
| Import discard | Import of a device preset drops unsaved edits. | "this import operation will discard them. Would you like to continue and discard the changes?" |
| Expression Pedal Assign | Offer to retarget the pedal. Checkbox "Stop warning of expression pedal auto-reassign". | "Assign Expression Pedal to … parameter of … model?" |
| Line 6 Account Login | Cloud sign-in. Also "Create a Line 6 Account". | "Logging in..." / "Failed to log into line6.com" |
| Network Failure | Cloud save or publish failed. | "Publish Failed" / "Changes were saved to your computer and will be uploaded automatically when internet access is restored." |
| Tuner block | The editor stops while the amp is in tuner mode. | "The application is unavailable when the device is in tuner mode." |
| No Connection! | Tone bar has no device. | "No Connection!" |
| About | `AboutDialog`. Assembly description only. | "Editor for Line 6 Spider V amplifiers" |
| Legal notices | `LegalNoticesDialog`. The page body is a vendor HTML document and is not copied here. | Title "LegalNotices" |
| Acceptance | `AcceptanceView`. A string says invalid website data displays nothing. The page itself was not recovered. | unverified |
| File choosers | Native dialogs, not a custom window. | "Load Spider V Tone", "Save Preset to Disk", "Import Spider V Preset", "Import Impulse Response", "Spider V Backup", "Restore Spider V". Filters `.svl6p`, `.wav`, `.svl6a`. |

`DoNotShowAgainableMessageBox` is the shared shell for the checkbox prompts.
`TitledWaitScreen` carries "Syncing Device Presets...", "Saving Preset...",
"Importing Preset..." and the other progress titles. Those are the same
dialog with a different title.

## Windows and macOS

Use the Windows regions for the proposed tab. The macOS bundle is a
different UI toolkit (AppKit storyboards, not WPF). Its window geometry was
not decoded, so no second wireframe is claimed. The tab plan already records
that macOS associates `.svl6p` and that both builds share the Parker seed.
A later unpack of input 7 should add a difference list only where a
storyboard disagrees with a row above.

## Owner questions

1. Leave Line 6 account, My Tones, CustomTone and cloud search out of the first tab? Recommendation: yes. The app must not need Line 6 services, and #404 already omits online services for the editors we ship.
2. Hide impulse responses, mic models, crossover and user IR until #543 shows a V30 command? Recommendation: yes. Drawing them would treat family ids as a V30 catalogue.
3. Keep the librarian as a hideable column of device slots? Recommendation: yes. That matches `HideShowLibrarianButton` and `appPropertyShowLibrarian`. The column starts visible.
4. Treat the horizontal block row as the tab, and ignore the vertical editor mode until a screenshot or storyboard shows it? Recommendation: yes. Both mode names exist. The default is unverified.
5. While tuner mode is active, show the Remote sentence and send nothing? Recommendation: yes, as a local block. Whether the amp entered that mode is #542, not a new control.
