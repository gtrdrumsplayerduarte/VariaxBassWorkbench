# Parallel work ownership

GitHub issues and the project boards are the progress and dependency source of
truth. This file records **who owns which files**, so that parallel agents never
edit the same code. It is not a task queue.

## Lanes

AC holds the lane queues, assignments, review routing and parked work. Read
them with `ac report work VariaxWorkbench`; GitHub issues stay the source of
truth for scope and acceptance. Free-lane selection is the rule below.

Shared files: add one self-contained bullet line per delivered item to
[status](status.md). Its Git union merge driver retains concurrent additions;
it can also retain both sides of conflicting edits or deletions, so the
Gatekeeper must review the merged ledger for duplicates, stale claims and
correct section placement. Coordinate edits to existing entries, multiline
blocks, headings and tables rather than relying on union. Touch `Cargo.toml`
or `src/lib.rs` only for the wiring your change needs. The Gatekeeper
reconciles conflicts in shared files during integration.

## Worktrees and delivery

Coordination runs through the host AC dispatcher (see
[AC coordination](../AGENTS.md#ac-coordination-owner-decision-2026-12-06) and
`~/.local/share/ac-dispatch/current/AC.md`).

- Before starting a requested feature, fix, or behavior change, create a
  GitHub issue or update the existing issue with the agreed scope and
  acceptance criteria. The Gatekeeper records the issue before queueing it
  with `ac assign issue`, and names the scope comments with `--read`.
- Before assigning or reassigning an issue, follow
  [Free lanes](#free-lanes). Read its live GitHub description, acceptance
  criteria, and relevant follow-up decisions. Compare them with current
  master, prior deliveries, and dependencies. Update stale issue text and
  record the agreed criteria on GitHub before queueing it.
- Reference the issue in the branch, delivery, and relevant commits. The
  Gatekeeper records the merged revision, verification evidence, and any
  outstanding deliverables on the issue. Close it only after every
  applicable deliverable is complete and verified. Keep it open after a
  partial merge or while hardware testing, package acceptance, or later
  feedback is pending. An issue left open for that acceptance does not
  reserve the lane once the assigned implementation has been reviewed,
  merged and verified. See [Free lanes](#free-lanes).
- Each assignment lists its required reading, starting with `AGENTS.md` and
  `docs/parallel-work.md` from current `origin/master` for a new lane. When a
  relevant rule changes, the Gatekeeper names the changed file and commit
  through AC. Use `git show origin/master:AGENTS.md` and
  `git show origin/master:docs/parallel-work.md` when the lane branch is older.
- Claim queued work with `ac claim issue ISSUE` and acknowledge a review or
  follow-up with `ac acknowledge delivery ID` when you begin. Send blockers
  with `ac ask issue`, and use `ac interrupt issue` for a checkpoint before
  stopping. Never end a turn waiting for an answer in chat.
- Work in your lane's permanent worktree,
  `.worktrees/ac-managed/Variax-Lane_<N>-worktree`. `ac claim issue` creates it
  on first use and switches it to branch `ac/issue-<number>`, created from
  `origin/master`. Any lane can continue a saved branch in its own folder.
  Create no other worktree or clone, and leave other agents' worktrees alone.
- Rebase onto `origin/master` before delivering.
- Run `scripts/check.sh full` once for delivery and report its test counts;
  use `scripts/check.sh quick TEST_FILTER...` for focused checks while working.
  Set `CARGO_TARGET_DIR` to the lane cache before invoking the script.
- Commit locally with focused commits. **No push and no PR.** Post the
  completed report on the issue and submit the exact tested commit with
  `ac report work_result ISSUE --head SHA --comment URL`. A Gatekeeper
  (Claude Code or Codex) integrates it after independent review (see
  AGENTS.md).
- Before submitting, check the worktree for tracked changes, untracked files,
  and ignored files that need to be kept. Stop worktree-local builds or
  watchers you started and move your shell to a stable directory outside the
  worktree. The report must name the absolute path of the worktree you used and
  explicitly confirm that you have left it and stopped worktree-local jobs.
  Include the branch, commit, test counts, what changed, and device impact.
  List local files to keep, including owner tools, evidence and private inputs,
  and any shared build path you used. If you cannot leave safely, report why
  through AC so the Gatekeeper can keep the worktree.
- AC returns review changes to the same lane, session and worktree. Repeat the
  delivery check and resubmit; the same reviewer re-reviews the fix.
- Keep one active implementation assignment per lane; AC holds the rest of a
  lane's queue. An issue left open for acceptance is not that assignment once
  its implementation has been reviewed, merged and verified. Target 30–60
  minutes of agent time per issue; after two review rounds, propose a split.

## Gatekeeper cycle

AC delivers work results, review verdicts, questions and receipts to the
Gatekeeper's inbox and wakes its pane. Nobody types into the Gatekeeper pane.
The Gatekeeper reads the delivery with `ac read inbox` and decides the current
issue AC presents. Review authority, required checks, and owner permissions
come from `AGENTS.md`. Apply the
[mandatory merge and handoff checklist](../AGENTS.md#mandatory-gatekeeper-merge-and-handoff-checklist-303)
in the same coordination cycle.

- [ ] Verify the issue and exact commit that passed independent review, and
  confirm through AC that the lane and reviewer have left the worktree and
  stopped their jobs. Approve it with `ac approve review`.
- [ ] Prepare the candidate with `ac prepare integration`, run the required
  offline merge checks on that exact merge in the Gatekeeper's own worktree
  (`ac open worktree COMMIT`), record them with `ac check integration`, and push only when `origin/master` still
  equals the pinned base. Verify the integrated commit on `origin/master`.
- [ ] Update each linked GitHub issue with its merge and verification. Close
  each issue once its acceptance criteria are verified. Record any remaining
  criteria on the issue and update the ledgers as applicable.
- [ ] Preserve required evidence and owner outputs, verify and report their
  new paths, then run `ac finish issue` (or `ac record integration` and
  `ac continue issue` for a phase) as described in
  [Worktree cleanup after merge](#worktree-cleanup-after-merge).
- [ ] Keep the lane queues filled following [Free lanes](#free-lanes). If a
  step is blocked, record the concrete blocker and next action on the issue
  and in AC, and report them before ending the cycle.

When the owner must decide, approve, or review something, record the question
with `ac ask owner` and continue unrelated authorized reviews. Discuss it in
the current chat when the owner is available here and in Owner Inbox when the
owner is traveling, and record the ruling with `ac answer owner`. Keep GitHub
open until its applicable acceptance criteria are verified. Keep one active
Gatekeeper. To replace the Gatekeeper, the outgoing one runs
`ac prepare handoff --notes TEXT` and refreshes the handoff snapshot under
`backups/gatekeeper/`; the incoming one runs `ac accept handoff TOKEN` from the
Gatekeeper pane and reconciles the snapshot and pending deliveries before
acting. The [archived watcher runbook](guides/herdr-handoff.md) only
reconciles deliveries from before AC was reinstated.

## Free lanes

A lane is free, and AC releases its worktree, as soon as the
assigned implementation has been reviewed, merged and verified on
`origin/master`. Track acceptance, package acceptance, and later feedback on
the issue while the lane takes the next job in its AC queue.

Incomplete or unmerged implementation reserves the lane and worktree unless
the owner explicitly approves parking. Park it with `ac park issue`, giving
the owner decision and a resume condition, and restart it with
`ac resume issue`. Record what remains, the concrete blocker, and the next
action on the issue.

Keep each lane's AC queue filled with current open canonical issues whose
remaining implementation fits the lane. Check each issue's live description,
acceptance criteria, recent decisions, current `origin/master`, dependencies,
and other active assignments, and correct stale criteria on GitHub before
queueing it. AC delivers a lane's next issue after its current one leaves the
queue; reorder with `ac promote`, `ac demote` and `ac move issue`. When a lane
moves to a different job, the Gatekeeper runs `ac new_chat ROLE` once AC has
verified the release of its previous work, and verifies the new session.
Confirm the receipt in AC before counting an assignment as delivered. If no
eligible issue is ready or receipt cannot be verified, record the concrete
blocker and next action and report it in the same cycle.

## Completed handoff template

Use these exact Markdown headings in this order for a completed delivery. Keep
each heading even if a section is empty. Write `None` or `Not applicable` as
appropriate. Use bullets, tables, and fenced command blocks within sections
when they help. Put recommendations under Remaining work.

```markdown
## Lane #<number>

### Result

- Issue, branch, commit, and what changed.

### Verification

- Checks performed, results and test counts, and any device activity.

### Remaining work

- Pending verification, blockers, or recommendations.

### Worktree handoff

- Absolute worktree path.
- Confirmation that you left it and stopped worktree-local jobs, or why you could not.
- Local files to keep and any shared build paths in use.
```

## Worktree cleanup after merge

Each role has at most one worktree, with a fixed name, and AC keeps it between
issues. `ac report worktrees` lists them and flags extras. AC refuses to reuse a
folder that has local files, or commits no branch keeps. Parked and waiting
issues keep only their branch. Once the assigned implementation is on verified
`origin/master`, release its worktree and free its lane immediately. Track
pending acceptance on the issue. Incomplete or unmerged implementation still
reserves its lane and worktree.

For an extra or historical checkout, check its GitHub issue and whether its
commits are on verified `origin/master`. Compare unmerged changes with current
work and keep meaningful work for review. Retire a clean, superseded experiment
only after confirming it has no remaining purpose and preserving its branch.

Confirm the lane has left and no shell, build, watcher or other process is
using the worktree or its build path. Review tracked, untracked, and ignored
files. Keep a checkout whose implementation is incomplete or unmerged. Also
keep active, genuinely unfinished and protected hardware-test checkouts. Before
releasing a lane worktree or removing any other checkout, sort a dirty tree. Move required private
evidence and owner-requested outputs to a stable, ignored directory under
`backups/evidence/issue-NNN/<topic>/` in the main checkout. Verify the files and report their new paths.
Discard rebuildable output, obsolete test binaries and checkout-only scratch
files. Shared build caches belong under the main checkout's ignored
`target/shared-builds/` directory.
For an old borrowed cache, stop its users, move only the cache they still
need, and tell them the new path before retiring the old checkout.

For a lane worktree, preserve its evidence first, then run
`ac finish issue ISSUE --merge SHA --comment URL`. AC verifies the GitHub
closure, takes the lane's folder off the branch, removes the local branch and
frees the lane. It keeps the folder; the published commit stays on `origin/master`. For a phase that leaves
the issue open, use `ac record integration` and `ac continue issue` instead.
For an extra checkout, from outside the worktree, remove one verified
worktree at a time with
`git worktree remove <validated-worktree-path>`, without force. If Git refuses, investigate
the reason and retry only after resolving it. Keep the branch and confirm the
worktree is gone from `git worktree list`.

## Boundaries

AGENTS.md governs hardware, gates and private data. In short: agents never run
the device tools or open USB, MIDI or audio devices; tests use fake transports
and injected sources and never read real `/proc` or `/sys`. Community members with supported
hardware can run the test cards under the existing disclaimer. Vendor packages, binaries, decompiled code, firmware, captures
and user data stay local and ignored. The UI art exception in AGENTS.md applies
to lane 2's `assets/ui/` only.

## Builds and scratch space

`target/shared-builds/` is mounted from the Storage drive's btrfs subvolume at
`/mnt/storage/Code/VariaxWorkbench/shared-builds` (`noatime,compress=zstd:1`).
Paths and `CARGO_TARGET_DIR` values stay the same. If the drive is missing, the
mount point is locked and empty: report it to the Gatekeeper and never build
elsewhere, including in a worktree or `/tmp`.

Use exactly one stable cache per lane: `lane1` through `lane6`. Gatekeeper
checks use `gatekeeper` with `CARGO_INCREMENTAL=0`; Mac check upload bundles use
`gatekeeper-mac`. Operations reviewers each use one cache, such as
`operations-1`. Create `laneN-darwin` or `laneN-windows` only when an issue
requires that target. Do not create probe, baseline, review or temporary caches.
Reuse the lane cache across issues. Never copy a repository, worktree or cache,
or build into another role's worktree. Operations reviewers read code rather
than rebuild when the lane's reported checks suffice.

Use `scripts/check.sh quick TEST_FILTER...` while working and
`scripts/check.sh full` once per delivery. Build Darwin/Windows targets and
release profiles only when the issue requires them.
Do not run `cargo clean` or delete a shared cache to fix a build without saying
so first; do not rebuild just to reread output.

Do not tee full build or test output into new logs on every run. Keep only
needed evidence, such as a tail or failure grep, overwrite it rather than
adding files, and never log under `target/shared-builds/`. Put small scratch
files in `/tmp` and delete them when done. Never put full builds or repository
copies there. Search with `rg` or `git grep` and read only what is needed; do
not scan `target/`, `backups/` or `vendor/` unless the task requires it.

Routine development and test builds omit debug information; the debugging
profile provides full symbols. Gatekeeper checks use the `gatekeeper` cache.
Keep hardware-test executables and required reports in an
`target/packages/` (latest build only); keep non-rebuildable private records under
`backups/evidence/issue-NNN/<topic>/`. Check for active Cargo
jobs before clearing any cache.

Do not build full project copies under `/tmp`, a 30 GB RAM disk shared by all
agents. A full link filled it and crashed `rust-lld` with SIGBUS on 2026-11-24.
Delete your own scratch copies when you finish.
