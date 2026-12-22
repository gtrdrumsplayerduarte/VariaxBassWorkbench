# Project instructions

## AC coordination (owner decision 2026-12-06)

The owner reinstated the host AC dispatcher with a process rewritten from
scratch. This project is enrolled in AC with base `master` and direct
integration. Every pane reads the shared guide at
`~/.local/share/ac-dispatch/current/AC.md` and uses `ac --help` and
`ac <command> --help` for syntax. Use the guide for AC commands and roles, and
this file for the project's gates, checks, hardware boundary and publication
rules.

- Send assignments, claims, questions, reviews, results and Gatekeeper
  handoffs through `ac`, not as direct Herdr messages. Run `ac read inbox`
  when AC wakes the pane. Keep durable findings and decisions on the GitHub
  issue.
- The Gatekeeper queues work with `ac assign issue ISSUE --lane SLOT
  --instructions TEXT`, repeating `--read URL` in reading order. It resets a
  worker that moves to a different job with `ac new_chat ROLE` and verifies
  the new session first. It transfers authority with `ac prepare handoff` and
  `ac accept handoff`, and keeps the Gatekeeper handoff snapshot under
  `backups/gatekeeper/` in step.
- Lanes claim with `ac claim issue`, work in the lane's own AC worktree,
  and submit the exact tested commit with `ac report work_result ISSUE --head
  SHA --comment URL`. They send blockers with `ac ask issue`.
- For independent review, AC routes each submitted revision to a free
  Operations slot that did not implement the issue. The reviewer finishes with
  `ac report review_result`. AC returns changes to the same lane and session
  and sends a pass to the Gatekeeper.
- Only the Gatekeeper asks the owner. Record each owner question with
  `ac ask owner` as the guide describes, and each ruling with
  `ac answer owner`. Discuss with the owner in the current chat when they are
  available here, and use Owner Inbox when they are traveling.
- Read the current state from AC rather than from Herdr panes:
  `ac report work VariaxWorkbench` for what each lane is running, what is
  queued, what is parked and what needs cleanup (add `--issue ISSUE` to trace
  one issue); `ac report operations` for reviews and CI in progress;
  `ac report submissions` for submitted results and verdicts;
  `ac report questions` for open owner questions; `ac report roles` for pane
  bindings; and `ac report health` for the service and delivery blockers.
  Park unfinished work only with `ac park issue`, recorded owner approval and
  a resume condition, and restart it with `ac resume issue`.
- The earlier direct Herdr relay, the Herdr Dispatcher and the older Agent
  Coordinator stay retired. Keep their archived ledgers for historical
  reconciliation only.

## Mandatory Gatekeeper merge and handoff checklist (#303)

The Gatekeeper must complete this checklist in the same coordination cycle
as each reviewed and verified lane merge. Record the outcome in AC and on the
GitHub issue.

1. Confirm through AC that the lane and the reviewer have left the clean lane
   worktree and that its worktree-local jobs have stopped. Review the exact
   head that passed independent review. Prepare the integration candidate
   with `ac prepare integration`, run the required offline merge checks on it,
   and record them with `ac check integration`. Verify that `origin/master`
   still equals the pinned base before pushing, then verify the integrated
   commit on `origin/master`.
2. Preserve durable evidence and owner-requested outputs under the main
   checkout's ignored `backups/evidence/issue-NNN/<topic>/`, and verify and report
   their new paths before
   any cleanup. Follow the
   [worktree cleanup procedure](docs/parallel-work.md#worktree-cleanup-after-merge)
   for private evidence.
3. Update each linked GitHub issue with the verified merge and checks.
   Close each issue directly once its acceptance criteria are verified, then
   run `ac finish issue ISSUE --merge SHA --comment URL` to release the lane's
   worktree and free the lane. AC keeps the folder for the lane's next issue. For a published phase of an issue that stays
   open, use `ac record integration` and queue the documented next phase with
   `ac continue issue`. Record pending criteria on open issues.
4. Decide the next issue AC presents to the Gatekeeper, and keep the lane
   queues filled with eligible canonical GitHub issues through
   `ac assign issue`. AC delivers each lane's next issue after its current one
   leaves the queue. Confirm the receipt in AC before counting an assignment
   as delivered.

If review, cleanup, issue eligibility, or delivery blocks the next step,
record the concrete blocker and next action on the issue and in AC, and report
them before ending the cycle. Incomplete or
unmerged work remains assigned unless the owner explicitly approves parking.
GitHub issue closure follows verified acceptance. Keep pending hardware tests,
package acceptance, and later feedback on the issue while the completed lane
moves on. All offline checks, hardware boundaries and publication rules
below apply.

The server-backed `backups/` holds only non-rebuildable, non-publishable
originals, analysis, device data and evidence. Never store builds, packages,
source copies, extracted output, downloadable tools or disposable logs there.
Release packages belong in `target/packages/`; keep only the latest build.
Do not use `git stash` or leave uncommitted work at the end of a cycle; commit
work in progress to its issue branch.

## Release builds

Use [the unified release command](docs/release-build.md). Build routine
hardware test sets locally with `--owner-delivery` for Linux, macOS and Windows.
Linux and macOS use the USB profile. The Windows GNU package supports offline
testing and requires a separate native Windows smoke check.
GitHub Actions dispatch requires explicit owner authorization. Use the
hosted workflow only for an authorized release or cross-platform build.
An authorized three-platform release set includes Linux, macOS and Windows.
Resolve the Git source once to a full commit SHA. Every package records the
same SHA and build number, its actual target and profile, and its checksums.
Deliver packages after verification and state which tests each profile can
run. Publication follows the existing release rules.

## Hardware boundary — user requirement

PODxt Live and Variax 600 are irreplaceable.

Under the 2026-11-30 decision (#449), community members with supported
hardware can run the test cards and report results under the [existing disclaimer](README.md#safety). Record what
was tested and identify any paths still untested on hardware.

**Devices the owner cannot test (owner decision 2026-12-01).** The owner
tests only the PODxt Live and the Variax 600. An issue for any other device
or interface closes once its work is merged and its offline acceptance is
verified. Its paths then ship open, labelled untested on hardware, under the
same disclaimer; stores and writes still follow their parity decisions.
Users test them and report back with their session trace, and a failure
report opens a new issue. Research issues still close on their own
acceptance criteria.

Agents never run device tools against real hardware or open USB, MIDI or
audio devices. Use captured data, fake transports and CPU emulation. Tests
must not enumerate real devices or read real `/proc` or `/sys`.

Live operations use hardware gates G1–G7 in `src/hardware_gates.rs`; there is
no G8 constant, and firmware install and reset stay outside the product scope
([gate notes](docs/hardware-gates.md)). Each
device path names its gate and goes through `run_if_unlocked`. Per-path
switches control build availability. A gate can be closed again by setting
its constant to `true`. There is no environment,
command-line, GUI or test override.

Only the owner changes gate or per-path switch constants. General permission
to work on this project does not grant gate permission. The owner does not
authorize anything by signing a GitHub issue. If an older gate note omits a
requested device option, ask the owner before dropping it.

**Backups (owner decision 2026-11-30, #470).** "Suggest one backup to the
user when the application starts for the first time; after that no more
backups are necessary. If the user does not want to back up, he can skip it,
or back up in the future." Owner decision 2026-12-01 (#512): "one offer
(button to select which ones to backup and then button to backup) - progress
should show (not only success or failure)". The app shows one first-launch
dialog that lists each verified device family with a checkbox, runs the
selected backups with live progress, and then shows each result (success or
failure, counts and folder). On the first verified connection for each family
in a launch, the app checks whether a complete library backup still verifies.
The default folder is `Documents/Rig Check/backup/`. A backup elsewhere counts
while its recorded path verifies. If no verified backup remains, the app
offers again. A remembered Skip suppresses the offer (#538). Stores (Variax
Write to device, Sync, bank names, String Volume,
and PODxt stores) then need no backup; backups stay available on demand.
Stored writes still follow the coefficient-parity decision recorded in
#6/#22. Owner-run test cards describe their own starting state, backups and
restoration.

**Editor sends and stores (owner decision 2026-11-25, after the #238 ladder and
listen-list passed).** The Variax editor may send programs to the guitar's
working buffer for live editing (#204). Write to device and Sync can store
presets. Read unmodified reloads stored settings, and Copy/Paste changes the
editor model and can audition the working buffer (#205). Live edits use the
original full upload or difference messages.
Workbench 1.75 `L6VariaxPatchManager.SendDevicePatch` calls
`SendDeviceEditBuffer` (0x43), sleeps 100 ms, sends 0x61 and calls
`WaitForAck` once for 0x71 with a 15 s timeout. On timeout it throws and
stops the task without resending. The editor performs no store read-back.

**Rig Check real runs (#267).** Rig Check covers each kind of device message
the app sends. Its save steps run only when every earlier step in the same
run passed. After any failure, the rest of the run is read-only. Audio steps
remain unavailable because audio is not implemented.

**Distribution (owner decision 2026-11-25, #273).** Builds are not signed or
notarized; there is no Apple developer account and none is planned. The
macOS app carries only an ad-hoc signature, which Apple silicon requires to
run. The disk image tells users how to authorize the app. Untested builds may
be published as GitHub alpha pre-releases, labelled untested. On macOS the
app must not depend on Line 6 or other third-party drivers (the Line 6 driver
is Intel-only, and none exists for Apple silicon). A direct USB connection,
built into the app, is allowed.

Firmware installation and reset are outside the product scope.
Firmware downloads, version comparison, static extraction and offline
reverse engineering are authorized. Latest firmware availability must not cause
an automatic update. GitHub issues and the linked project contain the work plan.

## Implementation

The product is written in Rust. Python and Java are offline analysis/reference
helpers. Do not contact third parties without explicit user instructions.

**Reverse-engineered and vendor material (owner decision 2026-11-25; replaces
the earlier wording).** Raw reverse-engineered material is never published.
That covers decompiled code, disassembly, vendor files as extracted,
installers, firmware images, captures and user data: they stay local and
ignored, and are never committed, attached to issues or uploaded as-is. What
the app needs in order to run may be committed and shipped, once re-packaged
for the app, with each item's source product, version and archive path
recorded. The owner considers this fair use: the app supports legacy gear and
does not compete with Line 6. The repository is public. Commit only what the
app actually uses:
- **UI art** (owner decision 2026-11-24, layout work #215–#217, #219, #224):
  Line 6 UI art from POD Farm 2, Variax Workbench and Line 6 Edit, under
  `assets/ui/`, with `assets/ui/SOURCES.md`.
- **Workbench HD art** (owner decision 2026-12-01, #474): device and
  guitar art from Workbench HD 2.15 and, for a device it has no image of,
  the other Line 6 apps, under `assets/ui/workbench-hd/`, with
  `assets/ui/workbench-hd/SOURCES.md`.
- **Variax model data** (#278): the body, pickup and special-model
  definitions the host engine needs to render programs, converted into the
  app's own format and built into the app, with a sources file.

Preserve originals. New copies must use atomic non-overwriting saves. **Editor Save
exception (owner decisions 2026-11-25, #241, and 2026-12-21, #633):** the
editors' Save may replace the eligible preset file opened or created in the
editor. For New Variax file, editor Save As and Variax Save model as, the owner
ruled "yes, allow replace with confirmation". These actions may replace an
eligible model or preset after Replace is confirmed. The existing file
must be a valid preset with an eligible filename and location. Libraries,
banks, collections and setlists require a fresh filename. The CLI requires
`--replace` for these actions to replace an existing file. Replacement
writes a temporary file in the same folder and renames it over the original.
Backups, logs, captures, vendor archives and firmware stay protected.
Exports and other copies stay non-overwriting. Validate
against original Java/native behavior where practical; label inference, emulated
behavior, real captures, and unverified behavior distinctly. Report partial
captures as partial; current-preset metadata is not a full backup.

**SSD rule.** Run builds and checks through `scripts/check.sh` and the unified
release command. Keep lane caches only in `target/shared-builds/<lane>` on the
Storage SSD. Run the full suite once per delivery; do not run `cargo clean` or
create new target folders. Check logs go to tmpfs. Run appropriate offline
compatibility/reference tests; tests must not open devices or require a guitar.

## CLI parity

Every user action in the app must have a CLI equivalent. Ship new actions,
families, models and capabilities with CLI coverage through the
[shared registry](docs/cli-coverage.md). Register new behavior through the
typed GUI action vocabulary and update command dispatch, help and offline
coverage checks together. Existing gaps must name their tracking issue.
Only the owner may accept an exemption and its reason. CLI device paths
reuse the GUI's family operations, gates, per-path switches, consent,
confirmation, Rig Check prerequisites and session logging. Destructive CLI
actions require explicit confirmation flags. The agent hardware boundary also applies to the CLI.

Use typed action helpers when wiring egui input. The offline
[GUI source guard](docs/cli-coverage.md#gui-source-guard) flags changes to raw
widget and input call sites. For each flagged site, verify its typed action,
redacted session log and CLI inventory row before updating the reviewed list.
Record gaps with their tracking issue and split.

## README status ledger

Keep the detailed ledger in [docs/status.md](docs/status.md) for verified work
and in [docs/roadmap.md](docs/roadmap.md) for pending or unavailable work.
Update the ledger whenever those states change. Attach precise test scope and
counts where supported. Distinguish disabled hardware features, unimplemented
features, observed failures, original-library oracle results and completed Rust
behavior. Do not mark simulation success as physical safety, audio equivalence,
recovery capability or permission to unlock hardware. Keep issue links and
status consistent with actual completion. README.md keeps short capability lists.
Update it only when user-visible capability changes.

## Documentation sprawl (owner decision 2026-11-30, #468)

1. Keep one living page per subject. Add a section to that page before
   creating another file.
2. When a conclusion is already in the status page or the living guide, move
   the investigation or finished handoff to `docs/archive/` or leave it on the
   GitHub issue.
3. A new file at `docs/` root needs an owner decision and a row in
   `docs/README.md`.
4. Do not copy a compile-time switch into prose. Name the user-visible path
   and link to the generated [switch page](docs/switch-state.md); the switch
   test fails the build when a page disagrees.
5. Put a new test card in `docs/test-cards/`. Leave a card under `src/` only
   while a Rust file includes that path.
6. Keep a script's steps in the script or in the one document that script
   reads. Do not add a second runbook.
7. Keep a hash-pinned input byte-stable until the pin, the generator and the
   committed output change in one commit.
8. Keep a living page under about 200 lines. Move checklist history to
   `docs/status-history.md` instead of growing the current page.

## Work tracking

Follow the disk and build-cache rules in [Builds and scratch space](docs/parallel-work.md#builds-and-scratch-space).

GitHub issues and the VariaxWorkbench project are the work-tracking source of
truth. Do not recreate or use TODO.md. The README summarizes user-visible
capabilities. The linked documentation records verification and pending work.
Respect native dependencies and keep at most one active implementation assignment
per lane. Each role has at most one permanent worktree, which AC owns; see
[Review and merge](#review-and-merge-owner-decision-2026-11-26). Once reviewed and tested, integrate durable source
changes into `origin/master`. Once that assigned implementation has been
reviewed, merged and verified, release its worktree with `ac finish issue` to free the lane
immediately. Track pending acceptance on the issue while freeing the
lane. Incomplete or
unmerged implementation still reserves its lane.
AC holds the lane queues, assignments and review routing; check them with
`ac report work`. Read `docs/parallel-work.md` for the evidence and cleanup
procedure. Do not duplicate another agent's assigned issues.

Target 30–60 minutes of agent time per issue; after more than two review rounds,
stop and propose splitting the issue.

## Product scope

**Release 1.0 parity gate (owner decision 2026-11-29, #389).** Match Line 6
Edit 3.06 functionality for PODxt Live and Variax Workbench 1.75 functionality
for the supported Variax 300/600 family. Match the original workflows, prompts,
operation order, messages per action, timing filters, and edit and Sync
semantics. Use the proven original flows without extra branches, checks or
retries. USB connection, transfer protocol, drivers and OS integration may
differ, including link identity and checked release. Preset/channel selection follows the originals: send
before the selected preset or channel is painted (#386). Any functional
departure needs an explicit owner decision. List every approved deviation in
the [approved deviations register](docs/original-parity-audit.md#approved-deviations-from-the-originals).
Review the [original parity audit](docs/original-parity-audit.md) before releasing 1.0.

**Editor backups and read-backs (owner decision 2026-11-29, #405).**
Perform exactly the backups, global and pack queries, and read-backs each
original performs for the same editor action. Keep extended checks in the
Rig Check, Device Check, probes and CLI test commands whose test
cards call for them. Identity, checked release and the rig lease still apply.

The hardware gate structure applies. Releases after 1.0 may
add features and improvements.

The final objective is one Rust app for guitar editing, POD editing, USB audio
recording/DAW integration, libraries and device-specific maintenance/update
workflows. Initial rig: Variax 600 + PODxt Live on Linux. Future targets include
Workbench HD/JTV-69, POD HD500X and additional independently verified models.
See docs/product-vision.md. Do not assume cross-family format/firmware or audio
compatibility. Roadmap scope does not authorize hardware access: opening audio
capture/playback streams also requires separate explicit user authorization.

## Long-term portability — user requirement

Prefer a self-contained Rust core for longevity across Linux, Windows and macOS.
Keep coefficient math, preset formats and protocol behavior controlled/versioned;
do not treat the host OS's transcendental math as a cross-platform compatibility
contract. Research-only Linux/MPFR/historical-runtime helpers must remain separate
from application runtime dependencies. Evaluate dependency maintenance, portability,
pinning and replacement paths before adopting new production dependencies.
Keep USB, audio and desktop OS interfaces behind thin replaceable adapters.
The application and each device-family module are shared across Linux, macOS,
and Windows. Keep format parsing, protocol exchanges, retry and operation
policy, and editor workflows in the shared code. Native connection adapters
own discovery, endpoint selection, opening, I/O and checked release. Expose
actual route capabilities to the shared app. Keep unsupported routes visible
as such without duplicating device workflows in OS branches. Add new devices
through reusable family implementations, model data, native connections where
needed and registration in the shared app. See [product vision](docs/product-vision.md#platform-and-device-boundaries).
Normal application operation must not require Line 6 services or external apps.
A self-contained core does not imply that OS integration can have no OS dependency,
or relax any hardware-access boundary.

## Review and merge (owner decision 2026-11-26)

Follow the server backup and work hygiene rules in the merge checklist:
keep only non-rebuildable private material in `backups/`, put the latest release
packages in `target/packages/`, and commit WIP rather than stashing or leaving
uncommitted changes at cycle end.

Claude Code and Codex are the Gatekeepers and coordinate through AC as
described in [AC coordination](#ac-coordination-owner-decision-2026-12-06).
The older Agent Coordinator stays retired: do not use its receipts, CI
approval or auto-merge. `AGENT_COORDINATOR.md` and `docs/archive/roles/` are
kept for history only; where they disagree with this file, this file applies.

**One permanent worktree per role (owner decision 2026-12-21).** AC creates,
names and reuses every worktree under `.worktrees/ac-managed/`, such as
`Variax-Lane_1-worktree`. `ac claim issue` puts a lane's folder on the issue's
branch. The Gatekeeper, Operations and research roles use
`ac open worktree COMMIT` when they need a checkout. Never create, rename or
move a worktree, and make no clones, including in `/tmp`. The repository root
stays on `master`: never switch it, or merge or test in it.
`ac report worktrees` lists every worktree and flags extras.

Lane agents work in their lane's worktree, on the issue's branch from
`origin/master`: local commits, no push, no PR, and an AC work result when
done. Each assignment names its required reading with `--read`, starting with
`AGENTS.md` and `docs/parallel-work.md` from current `origin/master` for a new
lane. When those rules change for an existing lane, the Gatekeeper sends it the
change and the commit that contains it through AC.

A Gatekeeper reviews the exact head that passed independent review against
each acceptance criterion and this file. It then merges the branch onto
current `origin/master` in the Gatekeeper's own AC worktree, runs the checks listed under
Implementation (plus the crate and probe checks when touched), and pushes that
tested result to `origin/master`. It also updates the issues and the ledgers
and completes the
[mandatory merge and handoff checklist](#mandatory-gatekeeper-merge-and-handoff-checklist-303).
An AC delivery, not a Herdr idle badge, tells the Gatekeeper that work is
waiting.

After committing and checking the worktree, the lane agent leaves it and stops
its worktree-local jobs before it submits. Its work result names the exact
commit, the absolute worktree path, any local files to keep and any shared
build path in use. If the agent cannot leave safely, it reports the reason
through AC and the worktree stays in place.

If review needs changes, AC returns the work to the same lane, session and
worktree. After the assigned implementation is reviewed, merged and verified
on `origin/master`, and the lane has left and no process is using the
worktree, the Gatekeeper preserves its evidence and releases the
worktree with `ac finish issue`; AC keeps the folder. Remove any worktree outside AC with
`git worktree remove` without force. Continue tracking pending acceptance on the issue. Move evidence and other durable local files into the
main checkout's ignored `backups/evidence/issue-NNN/<topic>/` and report their
new paths. Discard
verified disposable build output and checkout-only scratch work. Shared build
caches belong under the main checkout's ignored `target/shared-builds/`
directory. Move an older borrowed cache only after its users have stopped and
can switch to the new path.

Keep a worktree whose implementation is incomplete or unmerged. Also keep
active, genuinely unfinished, and protected hardware-test worktrees. A protected
hardware-test checkout is the separate checkout for that hardware test procedure.
Releasing the lane worktree of a reviewed, merged and verified
implementation leaves that procedure checkout in place and frees the lane.
Sort private evidence out of a dirty completed worktree before releasing it,
as `docs/parallel-work.md` describes.
For a historical checkout, check the associated GitHub issue, merge ancestry,
unique changes, and conflicts with current work. A clean, obsolete experiment
may be retired after confirming it has no remaining purpose and retaining its
branch. Follow the checks in `docs/parallel-work.md`.

Do not merge from, reset or switch the main checkout. Gatekeepers perform offline verification.
