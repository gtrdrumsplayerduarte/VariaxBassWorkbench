# Variax 500 Write to device and Sync contributor test

This card is for a contributor using their own Variax 500 running firmware 3.10, connected through the Windows standalone Variax USB Interface with WinUSB. The owner does not run this test. Follow the [safety disclaimer](../../README.md#safety). These stores write to guitar memory.

## Prepare a local test build

In your own checkout, change only these local constants from `true` to `false`:

- `VARIAX_500_WRITE_SELECTED_LOCKED` in `src/hardware_gates.rs` enables Write selected to device, Read unmodified from device and the 500 editor library binding.
- `VARIAX_500_SYNC_LOCKED` in `src/hardware_gates.rs` enables Sync to device.
- `VARIAX_500_BANK_NAMES_LOCKED` in `src/hardware_gates.rs` enables the bank-name read used to verify the restored Sync bank name. It also enables the separate **Write bank name to device** action.

Keep the shipped switch values unchanged. Do not open any other switch or hardware gate. Do not use **Write bank name to device** during this card. Change bank names only through the specified Sync flow. Build the Windows USB application locally with the normal release build. Connect only the Variax USB Interface to the Variax, install WinUSB for that interface, and do not use PODxt VDI for this card.

## Back up and choose test slots

1. Start the app and verify that it identifies a Variax 500 at firmware 3.10. The guitar tab should read **Variax 500**, without **offline only**. Use Device Check to make a **full library backup** into a fresh folder. Expect 60 of 60 presets and 12 of 12 bank names, with a complete verified result. Keep the folder and manifest unchanged.
2. Choose two unused or owner-approved test positions in the backup. Record each bank and position and the corresponding backup program file. Make sure you can restore each original from the verified backup before any store.
3. In the editor, open the downloaded library and confirm that the selected test positions match the backup. Keep the selector and guitar controls still during each operation.

Stop before writing if the identity, firmware, backup count, verification, chosen positions or restore source is uncertain.

## Write selected model

1. Edit one test position in the editor with a small, recognizable change. Do not edit another position.
2. Choose **Model actions → Write to device…** for that position. The same action is in the slot's right-click menu. Verify the confirmation names the exact bank and position, then confirm the overwrite.
3. Wait for completion. Use **Read unmodified from device** for that same position. Confirm the editor now shows the stored model and the modified marker clears.
4. Restore the original model from the backup. In the editor choose **New Variax file → Open backup folder as .vwb…**, select the verified backup folder, and let Workbench create the backup library file. Keep the edited test library open separately. In the backup library, use **Copy** on the original test position. Return to the edited test library and use **Paste** on the same position. Confirm the intended position is marked modified, then choose **Write to device** for that position and confirm the named overwrite.
5. In the edited test library, choose **Read unmodified from device** for the restored position. Compare its model with the original position in the opened backup library and confirm the modified marker is clear before continuing.

## Sync a bank name and preset

1. In the second approved test position, make one small, recognizable preset change. Rename that position's bank to a temporary name that you recorded.
2. Choose **Sync**. Confirm the review lists only the intended bank name and preset. Continue with **Write selected to Variax** and confirm the overwrite.
3. After Sync completes, read the test preset and bank name back. Confirm both saved values and that only the intended rows were included.
4. Restore both values from the backup library. In the backup library, copy the original test preset. Return to the edited test library and paste it into the same position. In the backup library, note the original bank name. Rename that bank in the edited test library to the recorded original name. Confirm Sync lists only that bank name and preset, then confirm **Write selected to Variax**.
5. After Sync completes, choose **Read unmodified from device** for the preset. Compare it with the opened backup library and confirm its modified marker clears. Read the bank name from the device using the bank-name read action, then compare the displayed name with the original name recorded from the backup library. Finish only after both match.

Stop after any unexpected target, missing acknowledgement, incomplete read, cleanup warning, device disconnect or uncertain result. Do not repeat a store to resolve an uncertain outcome.

## Report the result

Open **Help → Help → Diagnostics**, export the Workbench session log, and keep the export with the test notes. Record Windows version, app commit, Variax 500 firmware, route (standalone Variax USB Interface through WinUSB), backup verification and folder, both test positions, what you changed, confirmation results, read-back and restore results, and any message shown.

Report only checks you completed. If any step fails or leaves the guitar's state uncertain, open a new issue with the exported session log and the exact step, target and observed result. Do not continue testing an uncertain guitar state.
