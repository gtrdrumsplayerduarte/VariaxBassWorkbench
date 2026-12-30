# Variax Bass GUI read-only test card

For [#721](https://github.com/guirossibrum/VariaxWorkbench/issues/721), test the Bass 700/705 read controls in the Workbench app window. The CLI read paths passed a Bass 705 hardware test (firmware 2.01); the GUI path **passed on the same setup on 2026-12-28**, from the startup screen and from Home. This is a read-only test. Do not edit, write, sync, or store anything to the bass.

Follow the [safety disclaimer](../../README.md#safety). Use your own Variax Bass 705 with firmware 2.01 and a direct Variax USB Interface with the supported WinUSB driver on Windows. Keep other device applications closed. Use the same revision and USB profile for the GUI build and any earlier CLI capture you compare against.

## Before starting

- Choose a private folder with enough space and keep the original CLI capture unchanged.
- Use a new destination filename for each GUI read. The app refuses to replace existing files.
- Note the bass model, firmware, OS, route, app revision, and build number for your report.
- Do not proceed if the app shows an unexpected identity, route, or error.

## Read from the app window

1. Connect the bass and open Workbench. On the startup **Device connections** screen, the card should read **Variax Bass 705 Connected** and **Read-only device access**, with **Read active buffer…**, **Read one slot…** and **Read all slots…** beneath it. It should not say **Unverified firmware**. Run steps 2–6 from this screen. Then choose **Edit offline**, open **Home**, find the same controls beneath the detected bass and repeat steps 2–4 with new files.
2. Select **Read active buffer…** and save to a fresh JSON file. Expect `Saved 1 Variax Bass blocks.`
3. Select **Read one slot…**, choose **U1 green** (slot `40`), and save to another fresh file. Expect `Saved 1 Variax Bass blocks.`
4. Select **Read all slots…** and save to a fresh file. The app shows that a read is running and provides **Cancel bass read**. On success, expect `Saved 48 Variax Bass blocks.` The slots should be `40`–`6F` in order, each with a valid checksum.
5. Compare the files read from the connection screen with those read from Home. They should be byte-for-byte identical when the bass was not touched in between. Compare the active buffer and slot 40 files with the matching CLI captures. Compare all-slot block counts and checksums. On Bass 705 firmware 2.01, factory slots `58`–`6F` should match the corresponding 2.01 `.vxf` blocks word for word.
6. To check cancellation, start **Read all slots…** once more and press **Cancel bass read** before it finishes. Confirm the operation stops, reports cancellation, and does not replace any pre-existing file. Do not interrupt power or cables while a read is stopping.

Report each action as passed, failed, or not tested, include the exact status or error text, and say whether the saved files matched your CLI capture. Keep private capture files private; attach only a redacted session log if requested and safe to share. The connection window, the repeated read after an invalid reply and the Bass 700 have no hardware run yet.
