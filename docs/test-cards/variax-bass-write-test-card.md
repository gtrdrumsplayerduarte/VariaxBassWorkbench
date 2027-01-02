# Variax Bass store and live-edit contributor test

For [#723](https://github.com/guirossibrum/VariaxWorkbench/issues/723). This card is for a contributor using their own Variax Bass 705 with firmware 2.01 on a direct Variax USB Interface with WinUSB on Windows. The commands `bass-store` and `bass-live-edit` passed on a Bass 705 on 2 January 2027; the app menus that use them are **untested on hardware**. Follow the [safety disclaimer](../../README.md#safety). The store writes to the bass.

## Prepare a local test build

In your own checkout, change only `APPROVED_BASS_STORE` and `APPROVED_BASS_LIVE_EDIT` in `src/cli_device/bass.rs` from `false` to `true`. Do not commit that change. Keep other device applications closed.

## Back up

1. Connect the bass. The connection card should read **Variax Bass 705 Connected** and **Read and write device access**.
2. Choose **Read all slots…** twice, into two new files. Expect 48 blocks in each and two identical files. Keep them. Do not continue without this backup.
3. Pick one user slot you can spare and choose **Read one slot…** for it. This is the restore file.

## Live edit (RAM only)

4. Read one slot with a clearly different sound into its own file, for example F7 green. Select another sound on the bass and play it.
5. Choose **Send to active sound… → Pickup filters** with that file. The sound should change at once. Change the sound on the bass and return: the original sound should be back.
6. Repeat step 5 with **String levels** and with **Block enables**. Turn the amplifier down first; an unusual combination can be loud.
7. Read the slot of the sound you edited. It should match the backup.

## Store

8. Choose **Store in a slot…**, the spare slot and the file from step 4. Press **Cancel** in the question. Read the slot: nothing changed.
9. Repeat and press **Store**. Expect "Stored in … and read back." Select that slot and listen.
10. Store the restore file from step 3 in the same slot.
11. Choose **Read all slots…** into a new file. It should match the backup from step 2 byte for byte.

Keep the bass connected and powered during a store. If a store reports an error, do not repeat it. Wait two minutes and read the slot.

The app checks the checksum before it sends anything, so a build cannot send a wrong one. The bass's refusal of such a block (`72`) was recorded earlier with the contributor's own tool.

## Report the result

Export the session log from **Help → Help → Diagnostics**. Record each step as passed, failed or not tested, the exact message of any failure and whether the files matched. Keep the captures private.
