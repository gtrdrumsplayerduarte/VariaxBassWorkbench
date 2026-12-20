# Contributing to Variax Workbench

Thank you for helping. This guide is for anyone outside the maintainer team
who wants to report a problem, suggest a change, or send code.

`master` is the main branch of this repository. It holds the current,
tested state of the app, and every contribution is merged into it. All
pull requests target `master`.

Read the [code guidelines](CODE_GUIDELINES.md) before writing code. They
explain how the code is organised, the ten rules, the review levels and the
regression test rules that every pull request must follow.

## Before you start

- **Safety.** Variax Workbench is experimental software. Trying a build on
  your own equipment is your choice and at your own risk, as the
  [README safety notice](README.md#safety) says.
- **Release 1.0 copies the original apps.** Until 1.0, the app matches
  Line 6 Edit 3.06 for the PODxt Live and Variax Workbench 1.75 for the
  Variax 300/600. Only the USB connection, drivers and operating-system
  integration may differ. Other changes to behaviour wait for after 1.0
  unless the project owner decides otherwise.
- **Commit only what the app uses.** Artwork and model data the app needs
  are in the repository under `assets/`, each recorded in a `SOURCES.md`.
  Never attach or commit decompiled code, disassembly, Ghidra projects,
  firmware, installers, complete extractions or USB captures from Line 6
  software. Keep them in the folders `.gitignore` excludes, such as
  `analysis/`. A pull request that contains any of it is closed. See
  [What goes into the repository](CODE_GUIDELINES.md#what-goes-into-the-repository-and-what-stays-out).

## Report a bug or suggest a change

AC agents other than the Gatekeeper do not open issues, here or before
submitting code; they recommend new issues through AC instead ("New issues"
in the AC guide, `~/.local/share/ac-dispatch/current/AC.md`).

1. Search the open issues first. If one matches, add to it.
2. Choose the relevant form in the [issue template chooser](https://github.com/guirossibrum/VariaxWorkbench/issues/new/choose).
   For a bug, describe the steps, what happened, and what you expected.
   Include the build, operating system, and device context. Say which
   details you could not verify.

   - The build number (bottom right of the app window) and your operating
     system.
   - The devices, their firmware versions, and how they connect. For an
     offline issue, say that no device was involved.
   - Any useful screenshots or a redacted session log, if available
     (Help → Help → Diagnostics, export a copy; see [log locations](docs/session-log.md)).
3. If you know what the original Line 6 app does in the same situation, say
   so.
4. Ideas that change the original behaviour are welcome. They are labelled
   for after release 1.0 unless the project owner decides otherwise.

## Submit code

Code is accepted only as a pull request against `master`, from a branch in
your fork. Code sent any other way is not reviewed. Nobody outside the
maintainer team pushes to this repository.

1. **Start from an issue.** Pick an open issue, or open one first, and
   comment that you are taking it. For a change to a shared module (review
   Level 1 in the [code guidelines](CODE_GUIDELINES.md#review-levels)),
   agree the approach on the issue with a maintainer before you code.
2. **Branch from current `master`** in your fork, one issue per branch.
3. **Follow the [code guidelines](CODE_GUIDELINES.md).** Put the change
   in the right layer, and add the
   [regression tests](CODE_GUIDELINES.md#regression-tests) it needs.
   Tests must never open a real device.
4. **Run the checks** below and fix every warning.
5. **Rebase on current `master`** so the pull request merges cleanly.
6. **Open the pull request against `master`.** Link the issue, and state:
   - what changed;
   - which original behaviour it matches (the original class or method,
     described in your own words), or the project owner's decision if it
     departs from the original;
   - the test counts before and after;
   - which operating system and devices you tried it on, if any.
7. **Review.** A maintainer reviews the exact head of the pull request
   against the issue's acceptance criteria and comments on the pull
   request. Push fixes to the same branch; the pull request updates.
8. **Merge.** When the review is clean, a maintainer merges the pull request
   onto current `master` and runs the full checks, including a native macOS
   build check. On a clean pass the change lands on `master` with your
   commits kept. The issue stays open while required hardware or other
   acceptance checks are pending.

### Keep pull requests reviewable

- One issue per pull request. A pull request that fixes two things is split
  before review.
- Small enough to review in one sitting. Agree a large change on the issue
  first and split it into steps.
- Restructuring across many files is planned on its issue and merged as a
  whole, never piece by piece.

### Session log (audit) rules

Code that a user or a device can reach must leave a record in the session
log, so problems on real hardware can be diagnosed afterwards. In short:

- Every user action logs one typed event with its result, at TRACE.
- Every device operation logs its sends, replies, timeouts, retries, gate
  refusals and checked release, under one operation ID. Milestones use INFO,
  safe failures WARN, user-visible failures ERROR.
- Logging never adds device requests, and never records preset names, file
  paths, typed text or other user data.
- New events go into the typed vocabulary and are covered by a test.

The levels, the full list of what must be logged, and the rules are in
[Session log (audit) rules](CODE_GUIDELINES.md#session-log-audit-rules).
**These rules apply until release 1.0 and will change for V1**: public V1
packages record only ERROR and CRITICAL by default, and the audit rules will
be revised then.

### Changes that need the project owner's decision first

- Opening or closing a gate or switch constant.
- Adding an operating-system branch (`target_os`) in device workflow code.
- Any departure from the original app's behaviour, messages or sound.

## Checks before every pull request

Run these from the repository root:

```sh
cargo fmt --all -- --check
cargo clippy --all-features --all-targets -- -D warnings
cargo test --all-features
cargo check --no-default-features --features gui --all-targets
```

Run `cargo clippy` and `cargo test` the same way in `crates/line6-devices`
and `tools/variax-probe`. Maintainers also run the packaging tests and a
native macOS check of the binaries and tests before merging.

## Questions

Ask on the issue you are working on. Keep discussion of a change on its
issue or pull request so the decision is recorded with it.
