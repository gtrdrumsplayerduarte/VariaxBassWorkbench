//! A scripted person for tests, plus end-to-end runner tests.

use super::catalogue::{SaveNotice, Step, StepId};
use super::record::{Mode, Outcome, StepRecord};
use super::runner::{Answer, Decision, Operator, Progress, Question, ResultDecision, Retry};
use std::cell::Cell;

type GuidanceObserver = Box<dyn FnMut(StepId, &str)>;

/// Answers every card with `default`, except listed steps.
pub struct Script {
    pub accept: bool,
    pub start_decisions: std::collections::VecDeque<bool>,
    pub default: Decision,
    pub overrides: Vec<(StepId, Decision)>,
    /// Ask to stop while this step runs.
    pub stop_during: Option<StepId>,
    pub stop_after: Option<StepId>,
    pub save_typing: SaveTyping,
    pub save_overrides: Vec<(StepId, SaveTyping)>,
    pub retry: Retry,
    pub retry_choices: std::collections::VecDeque<Retry>,
    pub repeat_once: Option<StepId>,
    pub on_card: Option<Box<dyn FnMut(StepId)>>,
    pub on_prepare: Option<Box<dyn FnMut(StepId)>>,
    pub on_missed: Option<Box<dyn FnMut(StepId)>>,
    pub on_guidance: Option<GuidanceObserver>,
    pub stop_when: Option<Box<dyn Fn() -> bool>>,
    pub answer: Answer,
    pub cards: Vec<StepId>,
    pub card_notes: Vec<(StepId, String)>,
    pub notices: Vec<String>,
    pub progress: Vec<(StepId, Progress)>,
    pub accept_evidence: bool,
    pub retry_variax: bool,
    pub instructions: Vec<(StepId, String)>,
    pub questions: Vec<Question>,
    pub saves: Vec<String>,
    pub finished: Vec<(StepId, Outcome)>,
    pub different: Option<(StepId, String)>,
    current: Cell<Option<StepId>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SaveTyping {
    /// Type exactly what the notice asks for.
    Exact,
    Wrong,
    Skip,
}

impl Script {
    pub fn run_all() -> Self {
        Self {
            accept: true,
            start_decisions: Default::default(),
            default: Decision::Run,
            overrides: Vec::new(),
            stop_during: None,
            stop_after: None,
            save_typing: SaveTyping::Exact,
            save_overrides: Vec::new(),
            retry: Retry::Skip,
            retry_choices: std::collections::VecDeque::new(),
            repeat_once: None,
            on_card: None,
            on_prepare: None,
            on_missed: None,
            on_guidance: None,
            stop_when: None,
            answer: Answer::Yes,
            cards: Vec::new(),
            card_notes: Vec::new(),
            notices: Vec::new(),
            progress: Vec::new(),
            accept_evidence: true,
            retry_variax: false,
            instructions: Vec::new(),
            questions: Vec::new(),
            saves: Vec::new(),
            finished: Vec::new(),
            different: None,
            current: Cell::new(None),
        }
    }

    #[allow(dead_code)]
    pub fn outcome(&self, id: StepId) -> &Outcome {
        &self
            .finished
            .iter()
            .find(|(step, _)| *step == id)
            .expect("step finished")
            .1
    }
}

impl Operator for Script {
    fn accept_start(&mut self, notice: &str) -> bool {
        self.notices.push(notice.to_owned());
        if [
            super::variax_evidence::NOTICE,
            super::variax_evidence::RELAY_NOTICE,
        ]
        .contains(&notice)
        {
            self.accept_evidence
        } else {
            self.start_decisions.pop_front().unwrap_or(self.accept)
        }
    }

    fn confirm(&mut self, step: &Step, _: Mode, note: Option<String>) -> Decision {
        if let Some(note) = note {
            self.card_notes.push((step.id, note));
        }
        self.cards.push(step.id);
        if let Some(callback) = &mut self.on_card {
            callback(step.id);
        }
        self.current.set(Some(step.id));
        self.overrides
            .iter()
            .find(|(id, _)| *id == step.id)
            .map_or(self.default, |(_, decision)| *decision)
    }

    fn confirm_save(&mut self, notice: &SaveNotice) -> Option<String> {
        self.saves.push(notice.text());
        let typing = self
            .save_overrides
            .iter()
            .find(|(id, _)| Some(*id) == self.current.get())
            .map_or(self.save_typing, |(_, typing)| *typing);
        match typing {
            SaveTyping::Exact => Some(notice.confirmation.clone()),
            SaveTyping::Wrong => Some("store it".into()),
            SaveTyping::Skip => None,
        }
    }

    fn instruct(&mut self, step: StepId, see: &str, hear: &str) {
        if let Some(callback) = &mut self.on_guidance {
            callback(step, see);
        }
        self.instructions
            .push((step, format!("SEE {see} HEAR {hear}")));
    }

    fn variax_connected(&mut self) -> bool {
        std::mem::take(&mut self.retry_variax)
    }

    fn not_seen(&mut self, step: StepId, _: &str) -> Retry {
        if let Some(callback) = &mut self.on_missed {
            callback(step);
        }
        self.retry_choices.pop_front().unwrap_or(self.retry)
    }

    fn prepare_action(&mut self, step: StepId, see: &str, _: &str) -> Decision {
        if let Some(callback) = &mut self.on_guidance {
            callback(step, see);
        }
        if let Some(callback) = &mut self.on_prepare {
            callback(step);
        }
        Decision::Run
    }

    fn watch_action(
        &mut self,
        _: StepId,
        _: &str,
        _: std::sync::Arc<super::guided::ActionClock>,
    ) -> Box<dyn Fn() -> bool> {
        Box::new(|| false)
    }

    fn ask(&mut self, question: &Question) -> (Answer, String) {
        self.questions.push(question.clone());
        (self.answer, "scripted".into())
    }

    fn progress(&mut self, progress: Progress) {
        if let Some(step) = self.current.get() {
            if let Some(callback) = &mut self.on_guidance {
                callback(step, &progress.action);
            }
            self.progress.push((step, progress));
        }
    }

    fn finished(&mut self, record: &StepRecord) -> ResultDecision {
        self.finished.retain(|(id, _)| *id != record.id);
        self.finished.push((record.id, record.outcome.clone()));
        if self.stop_after == Some(record.id) && record.started.is_some() {
            return ResultDecision::Stop;
        }
        if self.repeat_once == Some(record.id) && record.can_repeat() {
            self.repeat_once = None;
            return ResultDecision::Repeat;
        }
        if self
            .different
            .as_ref()
            .is_some_and(|(id, _)| *id == record.id)
            && record.outcome.passed()
        {
            let (_, value) = self.different.take().expect("display response was present");
            return ResultDecision::Different(value);
        }
        ResultDecision::Continue
    }

    fn stop_requested(&self) -> bool {
        (self.stop_during.is_some() && self.current.get() == self.stop_during)
            || self.stop_when.as_ref().is_some_and(|stop| stop())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rig_check::catalogue::{
        PODXT_COMPATIBILITY, RIG_GUARD, RUN_ORDER, STEPS, VARIAX_EVIDENCE,
    };
    use crate::rig_check::port::{RealPort, RigScope};
    use crate::rig_check::practice::{Faults, SimRig, flash_index};
    use crate::rig_check::run_on;
    use crate::rig_check::run_practice;
    use crate::rig_check::runner::NoReport;
    use crate::rig_check::steps::RunData;
    use std::cell::RefCell;
    use std::rc::Rc;

    fn at_start(rig: &Rc<RefCell<SimRig>>) -> bool {
        let fresh = SimRig::new(Faults::default());
        let rig = rig.borrow();
        rig.podxt.playing == fresh.podxt.playing
            && rig.podxt.channel == fresh.podxt.channel
            && rig.podxt.stored == fresh.podxt.stored
            && rig.variax.active == fresh.variax.active
            && rig.variax.selected == fresh.variax.selected
            && rig.variax.stored == fresh.variax.stored
            && !rig.variax_claimed
            && rig.driver_bound
    }

    #[test]
    fn practice_mode_runs_the_whole_catalogue() {
        let mut person = Script::run_all();
        let (run, _, rig) = run_practice(
            Faults::default(),
            &mut person,
            &mut NoReport,
            RunData::default(),
        );
        assert!(run.finished && run.start_notice_accepted);
        for step in STEPS {
            let outcome = &run.step(step.id).outcome;
            if step.id == VARIAX_EVIDENCE {
                assert_eq!(
                    outcome.reason(),
                    Some(
                        "Skipped: your Variax reports firmware 3.10, the tested version. This check is only for other versions."
                    )
                );
                assert_eq!(outcome.code(), "skipped_verified_firmware");
                assert_eq!(
                    outcome.technical_note(),
                    Some("evidence mode not entered: firmware verified")
                );
            } else if step.id == PODXT_COMPATIBILITY {
                assert_eq!(outcome.code(), "skipped_verified_firmware");
            } else if step.not_in_this_version.is_some() {
                assert!(matches!(outcome, Outcome::NotAvailable(_)), "{}", step.id);
            } else {
                assert_eq!(
                    outcome,
                    &Outcome::Passed,
                    "{}: {:?}",
                    step.id,
                    run.step(step.id)
                );
            }
        }
        // Every offered step showed its card first, in run order.
        let offered: Vec<StepId> = RUN_ORDER
            .iter()
            .copied()
            .filter(|id| {
                *id != VARIAX_EVIDENCE
                    && *id != PODXT_COMPATIBILITY
                    && crate::rig_check::catalogue::step(*id)
                        .unwrap()
                        .not_in_this_version
                        .is_none()
            })
            .collect();
        assert_eq!(person.cards, offered);
        assert!(at_start(&rig), "the simulated rig is back at its start");
        assert!(run.rig_state.contains("starting"), "{}", run.rig_state);
    }

    #[test]
    fn the_engine_report_records_the_built_byte_hash_for_every_case() {
        let (run, _, _) = run_practice(
            Faults::default(),
            &mut Script::run_all(),
            &mut NoReport,
            RunData::default(),
        );
        let report = crate::rig_check::report::render_plain(&run, "test time");
        let expected = crate::rig_check::engine_check::builtin();
        let step = run.step(StepId(0, 3));
        assert_eq!(step.checksums.len(), expected.len() + 1);
        assert!(
            report.contains("Bundled model data (drop D audition): matches the expected SHA-256")
        );
        for case in expected {
            let hash = case.actual_sha256.as_deref().expect("built reference case");
            assert!(report.contains(&format!("{hash}  {} (built here)", case.name)));
        }
    }

    #[test]
    fn look_checks_pass_on_continue_and_block_live_edits_and_saves_on_a_difference() {
        let look_step = StepId(2, 2);
        for different in [None, Some("  Other tone  ")] {
            let mut person = Script::run_all();
            person.different = different.map(|value| (look_step, value.into()));
            let (run, _, rig) = run_practice(
                Faults::default(),
                &mut person,
                &mut NoReport,
                RunData::default(),
            );
            let look = run.step(look_step).look.as_ref().unwrap();
            assert_eq!(look.expected, "Practice 5B");
            assert_eq!(look.different.as_deref(), different);
            let report = super::super::report::render_plain(&run, "practice");
            if let Some(value) = different {
                assert!(matches!(person.outcome(look_step), Outcome::Failed(_)));
                let expected =
                    format!("Step 2.2 — Expected \"Practice 5B\" · On the device: {value:?}");
                assert!(report.find(&expected).unwrap() < report.find("Passed ").unwrap());
                for id in [StepId(4, 1), StepId(4, 2), StepId(5, 1), StepId(5, 2)] {
                    assert!(
                        matches!(&run.step(id).outcome, Outcome::SkippedNeeds(reason) if reason == "read-only from here: step 2.2 failed")
                    );
                    assert!(!person.cards.contains(&id));
                }
                assert!(person.saves.is_empty());
                assert_eq!(rig.borrow().variax.stores, 0);
            } else {
                assert!(person.outcome(look_step).passed());
                for id in [StepId(2, 3), StepId(4, 1), StepId(7, 3)] {
                    let step = run.step(id);
                    assert!(step.outcome.passed() && step.look.is_some());
                }
                assert!(run.step(StepId(5, 1)).outcome.passed());
                assert!(report.contains("On the device: not reported different"));
            }
        }
    }

    fn assert_progress(script: &Script, id: StepId, units: &str, total: usize) {
        let seen: Vec<_> = script
            .progress
            .iter()
            .filter_map(|(step, progress)| {
                let (done, limit, measure) = progress.count?;
                if *step != id || measure != units {
                    return None;
                }
                assert_eq!(limit, total, "{id}");
                assert!(!progress.action.is_empty());
                Some(done)
            })
            .collect();
        assert!(!seen.is_empty(), "{id}: no {units} progress");
        assert_eq!(seen.len() % (total + 1), 0, "{id}: {seen:?}");
        for group in seen.chunks_exact(total + 1) {
            assert!(group.iter().copied().eq(0..=total), "{id}: {group:?}");
        }
    }

    #[test]
    fn repeated_work_reports_completed_counts_and_guided_waits_have_a_limit() {
        let mut person = Script::run_all();
        run_practice(
            Faults::default(),
            &mut person,
            &mut NoReport,
            RunData::default(),
        );
        for (id, units, total) in [
            (StepId(2, 3), "channels", 1),
            (StepId(2, 5), "entries", 299),
            (StepId(3, 4), "presets", 60),
            (StepId(3, 5), "presets", 1),
            (StepId(5, 4), "slots", 2),
        ] {
            assert_progress(&person, id, units, total);
        }
        for id in [
            StepId(3, 3),
            StepId(3, 4),
            StepId(3, 5),
            StepId(4, 2),
            StepId(4, 3),
            StepId(4, 4),
            StepId(4, 5),
            StepId(5, 1),
            StepId(5, 3),
            StepId(5, 4),
            StepId(7, 1),
        ] {
            assert_progress(&person, id, "reads", 35);
        }
        for id in [
            StepId(6, 1),
            StepId(7, 1),
            StepId(7, 2),
            StepId(7, 3),
            StepId(7, 4),
            StepId(7, 5),
        ] {
            assert!(
                person.progress.iter().any(|(step, progress)| {
                    *step == id && progress.guided && progress.action.starts_with("Watching for")
                }),
                "{id}"
            );
        }
        for fault in [
            Faults {
                unverified_variax: true,
                ..Faults::default()
            },
            Faults {
                unverified_podxt: true,
                ..Faults::default()
            },
        ] {
            let mut person = Script::run_all();
            run_practice(fault, &mut person, &mut NoReport, RunData::default());
            assert_progress(&person, VARIAX_EVIDENCE, "reads", 35);
        }
    }

    #[test]
    fn silent_stores_report_the_confirmation_limit_then_the_two_minute_hold() {
        use std::time::Duration;
        for (id, receipt, faults) in [
            (
                StepId(5, 1),
                15,
                Faults {
                    silent_variax_store: true,
                    ..Faults::default()
                },
            ),
            (
                StepId(5, 2),
                7,
                Faults {
                    silent_podxt_store: true,
                    ..Faults::default()
                },
            ),
        ] {
            let mut person = Script::run_all();
            run_practice(faults, &mut person, &mut NoReport, RunData::default());
            let waits: Vec<_> = person
                .progress
                .iter()
                .filter_map(|(step, progress)| {
                    (*step == id)
                        .then_some(progress.wait?)
                        .map(|wait| wait.as_secs())
                })
                .collect();
            assert_eq!(waits, [receipt, Duration::from_mins(2).as_secs()]);
        }
    }

    #[test]
    fn repeating_a_listening_step_sends_and_returns_again_without_repeating_saves() {
        let id = StepId(4, 3);
        let mut person = Script::run_all();
        person.repeat_once = Some(id);
        let (run, _, rig) = run_practice(
            Faults::default(),
            &mut person,
            &mut NoReport,
            RunData::default(),
        );
        assert_eq!(run.prior_attempts.len(), 1);
        for step in [&run.prior_attempts[0], run.step(id)] {
            assert_eq!(step.id, id);
            assert!(step.outcome.passed());
            assert!(
                step.messages
                    .iter()
                    .any(|line| line.contains("OUT f0 00 01 0c 07 00 43"))
            );
            assert!(
                !step
                    .messages
                    .iter()
                    .any(|line| line.contains("OUT f0 00 01 0c 07 00 61"))
            );
            assert!(
                step.result
                    .iter()
                    .any(|line| line.contains("all 1,092 words match the start"))
            );
        }
        assert!(!run.step(StepId(5, 1)).can_repeat());
        assert!(at_start(&rig));
        assert!(
            super::super::report::json(&run, "practice")
                .contains(r#""prior_attempts":[{"id":"4.3""#)
        );
    }

    #[test]
    fn repeating_a_library_read_keeps_both_backups_and_uses_the_latest_for_save() {
        let mut person = Script::run_all();
        person.repeat_once = Some(StepId(3, 4));
        let folder = tempfile::tempdir().unwrap();
        let (run, _, _) = run_practice(
            Faults::default(),
            &mut person,
            &mut NoReport,
            RunData {
                evidence_dir: Some(folder.path().into()),
                ..RunData::default()
            },
        );
        for name in ["variax-library", "variax-library-attempt-2"] {
            line6_devices::backup::verify_manifest(&folder.path().join(name)).unwrap();
        }
        assert!(run.step(StepId(5, 1)).outcome.passed());
        assert!(
            person
                .saves
                .iter()
                .any(|notice| notice.contains("variax-library-attempt-2/14-Spank-1.bin"))
        );
    }

    #[test]
    fn nothing_runs_without_an_explicit_run() {
        let mut person = Script::run_all();
        person.default = Decision::Skip;
        let (run, _, rig) = run_practice(
            Faults::default(),
            &mut person,
            &mut NoReport,
            RunData::default(),
        );
        assert!(rig.borrow().written.is_empty(), "nothing was sent");
        for step in STEPS {
            assert!(!run.step(step.id).outcome.passed(), "{}", step.id);
        }
        let mut person = Script::run_all();
        person.accept = false;
        let (run, _, rig) = run_practice(
            Faults::default(),
            &mut person,
            &mut NoReport,
            RunData::default(),
        );
        assert!(person.cards.is_empty() && rig.borrow().written.is_empty());
        assert!(run.rig_state.contains("Nothing ran"));
    }

    #[test]
    fn a_podxt_only_run_skips_variax_and_still_offers_the_podxt_save() {
        let mut person = Script::run_all();
        let faults = Faults {
            variax_silent: true,
            ..Faults::default()
        };
        let (run, _, _) = run_practice(faults, &mut person, &mut NoReport, RunData::default());
        assert!(matches!(
            run.step(StepId(3, 1)).outcome,
            Outcome::SkippedNotApplicable(_)
        ));
        for id in [
            StepId(3, 2),
            StepId(3, 3),
            StepId(3, 4),
            StepId(4, 2),
            StepId(5, 1),
        ] {
            assert!(
                matches!(run.step(id).outcome, Outcome::SkippedNotApplicable(_)),
                "{id}: {:?}",
                run.step(id).outcome
            );
            assert!(!person.cards.contains(&id), "{id} was not offered");
        }
        assert!(
            run.step(StepId(2, 2)).outcome.passed(),
            "PODxt steps still run"
        );
        assert!(run.step(StepId(5, 2)).outcome.passed());
        assert_eq!(
            run.rig_description,
            "PODxt Live 3.01 (tested), Variax: not connected"
        );
    }

    #[test]
    fn no_podxt_leaves_computer_checks_available() {
        let mut person = Script::run_all();
        let (run, _, rig) = run_practice(
            Faults {
                podxt_absent: true,
                ..Faults::default()
            },
            &mut person,
            &mut NoReport,
            RunData::default(),
        );
        assert!(run.step(StepId(0, 3)).outcome.passed());
        assert!(matches!(
            run.step(StepId(2, 1)).outcome,
            Outcome::SkippedNotApplicable(_)
        ));
        assert!(run.rig_description.starts_with("No PODxt Live found"));
        assert!(rig.borrow().written.is_empty());
    }

    #[test]
    fn retrying_after_a_cable_check_can_find_the_guitar() {
        let rig = SimRig::shared(Faults {
            variax_silent: true,
            ..Faults::default()
        });
        let mut port = crate::rig_check::port::PracticePort::new(rig.clone());
        let mut person = Script::run_all();
        person.retry_variax = true;
        person.on_prepare = Some(Box::new(move |step| {
            if step == StepId(3, 1) {
                rig.borrow_mut().variax.connected = true;
            }
        }));
        let (run, _) = run_on(&mut port, &mut person, &mut NoReport, RunData::default());
        assert!(run.step(StepId(3, 1)).outcome.passed());
        assert!(
            person
                .instructions
                .iter()
                .any(|(step, text)| *step == StepId(3, 1) && text.contains("Check the VDI cable"))
        );
    }

    #[test]
    fn two_differing_readback_words_show_both_bit_masks_and_stop_later_writes() {
        let mut person = Script::run_all();
        let (run, _, rig) = run_practice(
            Faults {
                change_uploaded_words_once: true,
                ..Faults::default()
            },
            &mut person,
            &mut NoReport,
            RunData::default(),
        );
        let step = run.step(StepId(4, 2));
        assert!(matches!(step.outcome, Outcome::Failed(_)));
        let details = step.technical_lines().collect::<Vec<_>>().join("\n");
        assert!(details.contains("word 2 (pickups)"));
        assert!(details.contains("XOR 0x000001 · 1 bit(s)"));
        assert!(details.contains("word 680 (pitch/tuning)"));
        assert!(details.contains("XOR 0x000003 · 2 bit(s)"));
        assert_eq!(rig.borrow().variax.stores, 0);
    }

    #[test]
    fn only_an_ambiguous_variax_byte_match_needs_the_selector() {
        for duplicate in [false, true] {
            let rig = SimRig::shared(Faults::default());
            let mut port = crate::rig_check::port::PracticePort::new(rig.clone());
            let start = rig.borrow().variax.selected.unwrap();
            if duplicate {
                let mut model = rig.borrow_mut();
                let other = crate::rig_check::variax_reads::other_preset(start);
                model.variax.stored[flash_index(other)] = model.variax.active;
            }
            let mut person = Script::run_all();
            let (run, data) = run_on(&mut port, &mut person, &mut NoReport, RunData::default());
            assert!(run.step(StepId(3, 4)).outcome.passed());
            assert_eq!(data.start_preset, Some(start));
            assert!(!data.variax_unsaved);
            let selector_requests = person
                .instructions
                .iter()
                .filter(|(step, _)| *step == StepId(3, 4))
                .count();
            assert_eq!(selector_requests, if duplicate { 2 } else { 0 });
        }
    }

    #[test]
    fn starting_edits_are_reported_and_both_buffers_are_restored() {
        let rig = SimRig::shared(Faults::default());
        let mut port = crate::rig_check::port::PracticePort::new(rig.clone());
        let start = {
            let mut model = rig.borrow_mut();
            let channel = model.podxt.channel.unwrap() as usize;
            model.podxt.stored[channel][32 + 15] = 75;
            model.podxt.playing[32 + 15] = 61;
            model.podxt.stored[channel][32 + 21] = 38;
            model.podxt.playing[32 + 21] = 1;
            model.variax.active[2] ^= 1;
            let mut image = line6_devices::family::variax::procedures::pack(&model.variax.active);
            line6_devices::family::variax::procedures::set_firmware_checksum(&mut image);
            model.variax.active = crate::rig_check::procedures::unpack_program(&image);
            (model.podxt.playing, model.variax.active)
        };
        let mut person = Script::run_all();
        let (run, _) = run_on(&mut port, &mut person, &mut NoReport, RunData::default());
        let tech = run
            .step(StepId(2, 5))
            .technical_lines()
            .collect::<Vec<_>>()
            .join("\n");
        assert!(tech.contains("2 unsaved changes"));
        assert!(tech.contains("mid (CC 15)"));
        assert!(tech.contains("presence (CC 21)"));
        assert!(
            run.step(StepId(3, 4))
                .comparisons
                .iter()
                .any(|diff| diff.summary.contains("unsaved changes"))
        );
        assert!(
            run.step(StepId(6, 2)).outcome.passed(),
            "{:?}",
            run.step(StepId(6, 2)).result_lines()
        );
        assert!(
            run.step(StepId(5, 1)).outcome.passed(),
            "{:?}",
            run.step(StepId(5, 1)).outcome
        );
        assert_eq!(rig.borrow().podxt.playing, start.0);
        assert_eq!(rig.borrow().variax.active, start.1);
    }

    #[test]
    fn failed_guided_check_makes_the_guard_read_only_with_unsaved_starting_edits() {
        let rig = SimRig::shared(Faults::default());
        {
            let mut model = rig.borrow_mut();
            let channel = model.podxt.channel.unwrap() as usize;
            model.podxt.stored[channel][32 + 15] = 75;
            model.podxt.playing[32 + 15] = 61;
            model.variax.active[2] ^= 1;
            let mut image = line6_devices::family::variax::procedures::pack(&model.variax.active);
            line6_devices::family::variax::procedures::set_firmware_checksum(&mut image);
            model.variax.active = crate::rig_check::procedures::unpack_program(&image);
        }
        let changed = rig.clone();
        let mut person = Script::run_all();
        person.different = Some((StepId(7, 3), "unexpected display".into()));
        person.on_card = Some(Box::new(move |id| {
            if id == RIG_GUARD {
                changed.borrow_mut().podxt.playing[32 + 15] = 50;
            }
        }));
        let mut port = crate::rig_check::port::PracticePort::new(rig);
        let (run, _) = run_on(&mut port, &mut person, &mut NoReport, RunData::default());
        assert!(matches!(run.step(StepId(7, 3)).outcome, Outcome::Failed(_)));
        let guard = run.step(RIG_GUARD);
        assert!(matches!(guard.outcome, Outcome::Failed(_)));
        assert!(
            !guard.messages.iter().any(|line| line.contains("OUT c0")
                || line.contains("OUT f0 00 01 0c 07 00 43")
                || line.contains("OUT f0 00 01 0c 03 74")),
            "{:?}",
            guard.messages
        );
    }

    #[test]
    fn finished_report_describes_the_rig_after_stop() {
        for (stop, final_check, expected) in [
            (
                StepId(0, 1),
                Decision::Skip,
                "no device step ran; the devices were not touched.",
            ),
            (
                StepId(2, 2),
                Decision::Skip,
                "The final rig check (6.2) was skipped. Device steps that ran: 1.1, 2.1, 1.2. Confirm the rig by hand.",
            ),
            (
                StepId(0, 1),
                Decision::Run,
                "no device step ran; the devices were not touched.",
            ),
        ] {
            let mut person = Script::run_all();
            person
                .overrides
                .extend([(stop, Decision::Stop), (RIG_GUARD, final_check)]);
            let (run, _, _) = run_practice(
                Faults::default(),
                &mut person,
                &mut NoReport,
                RunData::default(),
            );
            assert!(run.finished);
            assert_eq!(run.stopped_at, Some(stop));
            assert_eq!(
                run.step(RIG_GUARD).started.is_some(),
                final_check == Decision::Run,
            );
            let report = crate::rig_check::report::render_plain(&run, &run.started);
            assert!(
                report
                    .lines()
                    .any(|line| line == format!("Rig state: {expected}")),
                "{}",
                run.rig_state
            );
            assert!(!report.contains("Not checked yet"));
        }
    }

    #[test]
    fn stop_at_any_step_leaves_the_rig_at_its_start() {
        for &stop in RUN_ORDER.iter().filter(|id| **id != RIG_GUARD) {
            for during in [false, true] {
                let mut person = Script::run_all();
                if during {
                    person.stop_during = Some(stop);
                } else {
                    person.overrides.push((stop, Decision::Stop));
                }
                let (run, _, rig) = run_practice(
                    Faults::default(),
                    &mut person,
                    &mut NoReport,
                    RunData::default(),
                );
                if !person.cards.contains(&stop) {
                    continue;
                }
                assert_eq!(*person.cards.last().unwrap(), RIG_GUARD, "{stop}");
                assert!(
                    at_start(&rig),
                    "stop at {stop} (during: {during}): {:?}",
                    run.step(RIG_GUARD)
                );
                assert!(
                    run.step(RIG_GUARD).outcome.passed(),
                    "{stop}: {:?}",
                    run.step(RIG_GUARD)
                );
                assert!(!run.rig_state.is_empty());
                assert!(run.stopped_at.is_some(), "{stop}");
            }
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_inventory_step_preserves_unavailability_and_redacts_descriptors() {
        use crate::rig_check::{computer::linux::synthetic_machine, redact::Redactor, report};

        let inventory = StepId(0, 2);
        let scope = RigScope::default();
        let mut person = Script::run_all();
        person.default = Decision::Skip;
        person.overrides = vec![(inventory, Decision::Run)];
        let mut unavailable = RealPort::with_system(
            &scope,
            Box::new(crate::rig_check::computer::MemFs::default()),
        );
        let (run, data) = run_on(
            &mut unavailable,
            &mut person,
            &mut NoReport,
            RunData::default(),
        );
        assert_eq!(
            run.step(inventory).outcome,
            Outcome::Failed("USB inventory unavailable.".into())
        );
        assert!(data.usb.is_none());
        assert!(
            report::render(&run, &Redactor::default(), "fixture")
                .contains("USB devices: unavailable")
        );

        let serial = "SYNTHETIC-SERIAL-250";
        let mut tree = synthetic_machine(true, true);
        tree.file("sys/bus/usb/devices/1-2/serial", serial)
            .file(
                "sys/bus/usb/devices/1-2/product",
                &format!("Fixture PODxt {serial}"),
            )
            .file(
                "sys/bus/usb/devices/1-2/manufacturer",
                &format!("Fixture maker {serial}"),
            );
        let mut port = RealPort::with_system(&scope, Box::new(tree));
        let mut person = Script::run_all();
        person.default = Decision::Skip;
        person.overrides = vec![(inventory, Decision::Run)];
        let (run, data) = run_on(&mut port, &mut person, &mut NoReport, RunData::default());
        assert!(run.step(inventory).outcome.passed());
        let label = format!("Fixture PODxt {}", Redactor::serial_tag(serial));
        assert!(
            run.step(inventory)
                .result
                .contains(&format!("Port 1-2: {label}"))
        );
        let view = data.usb.unwrap();
        let device = view.podxt_lives()[0];
        assert_eq!(device.serial.as_deref(), Some(serial));
        assert_eq!(
            device.manufacturer.as_deref(),
            Some(format!("Fixture maker {}", Redactor::serial_tag(serial)).as_str())
        );
        let report = report::render(&run, &Redactor::default(), "fixture");
        assert!(report.contains(&label));
        assert!(!report.contains(serial));
    }

    #[test]
    fn real_mode_never_offers_audio_cards() {
        let mut person = Script::run_all();
        let scope = RigScope::default();
        let mut port = RealPort::with_system(
            &scope,
            Box::new(crate::rig_check::computer::linux::synthetic_machine(
                true, true,
            )),
        );
        let (run, _) = run_on(&mut port, &mut person, &mut NoReport, RunData::default());
        for id in [StepId(8, 2), StepId(8, 3), StepId(8, 4), StepId(8, 5)] {
            assert!(matches!(run.step(id).outcome, Outcome::NotAvailable(_)));
            assert!(!person.cards.contains(&id));
        }
    }

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    #[test]
    fn real_mode_offline_platforms_only_offer_computer_checks() {
        let notice = crate::offline_device_notice().unwrap();
        let mut person = Script::run_all();
        let scope = RigScope::default();
        let mut port = RealPort::with_system(
            &scope,
            Box::new(crate::rig_check::computer::linux::synthetic_machine(
                true, true,
            )),
        );
        let (run, _) = run_on(&mut port, &mut person, &mut NoReport, RunData::default());
        for step in STEPS.iter().filter(|step| step.needs_device_approval()) {
            assert_eq!(
                run.step(step.id).outcome,
                Outcome::NotAvailable(notice.into()),
                "{}",
                step.id
            );
        }
        assert_eq!(
            person.cards,
            [StepId(0, 1), StepId(0, 2), StepId(0, 3), StepId(8, 1)]
        );
        assert!(person.cards.iter().all(|id| run.step(*id).outcome.passed()));
    }

    #[test]
    fn a_failure_or_unpassed_step_prevents_later_saves() {
        for (faults, skip, reason) in [
            (
                Faults {
                    driver_not_returned: true,
                    ..Faults::default()
                },
                false,
                "read-only from here: step 1.2 failed",
            ),
            (
                Faults::default(),
                true,
                "read-only from here: step 4.2 did not pass",
            ),
        ] {
            let mut person = Script::run_all();
            if skip {
                person.overrides.push((StepId(4, 2), Decision::Skip));
            }
            let (run, _, rig) =
                run_practice(faults, &mut person, &mut NoReport, RunData::default());
            for id in [StepId(5, 1), StepId(5, 2), StepId(5, 3), StepId(5, 4)] {
                assert_eq!(run.step(id).outcome, Outcome::SkippedNeeds(reason.into()));
                assert!(!person.cards.contains(&id));
            }
            assert!(person.saves.is_empty());
            assert_eq!(rig.borrow().variax.stores, 0);
            assert_eq!(rig.borrow().podxt.stores, 0);
        }
    }

    #[test]
    fn new_steps_use_the_expected_device_messages_and_restore_the_rig() {
        let mut person = Script::run_all();
        let (run, _, rig) = run_practice(
            Faults::default(),
            &mut person,
            &mut NoReport,
            RunData::default(),
        );
        for (id, prefixes) in [
            (
                StepId(2, 6),
                &["OUT f0 00 01 0c 03 0e", "OUT f0 00 01 0c 03 57"][..],
            ),
            (StepId(4, 4), &["OUT f0 00 01 0c 07 00 3b", "OUT c0"][..]),
            (
                StepId(4, 5),
                &[
                    "OUT f0 00 01 0c 07 00 3b",
                    "OUT f0 00 01 0c 07 00 43",
                    "OUT c0",
                ][..],
            ),
            (StepId(4, 6), &["OUT f0 00 01 0c 03 74"][..]),
            (StepId(4, 7), &["OUT c0 12", "OUT c0 11"][..]),
            (
                StepId(4, 8),
                &["OUT b0 45 7f", "OUT f0 00 01 0c 03 57", "OUT b0 45 00"][..],
            ),
            (
                StepId(5, 3),
                &["OUT f0 00 01 0c 07 00 61 0e", "OUT f0 00 01 0c 07 00 61 0e"][..],
            ),
            (
                StepId(5, 4),
                &["OUT f0 00 01 0c 07 00 61 0e", "OUT f0 00 01 0c 07 00 61 0d"][..],
            ),
            (StepId(7, 5), &["IN  b0"][..]),
        ] {
            let step = run.step(id);
            assert!(step.outcome.passed(), "{id}: {:?}", step.outcome);
            let mut lines = step.messages.iter();
            for prefix in prefixes {
                assert!(
                    lines.any(|line| line.contains(prefix)),
                    "{id}: missing {prefix}"
                );
            }
        }
        assert!(at_start(&rig));
    }

    #[test]
    fn the_start_preset_is_found_and_restored_after_a_damaged_read() {
        let mut person = Script::run_all();
        let faults = Faults {
            damage_span_reply: Some(3),
            drop_first_variax_identity_packet: true,
            ..Faults::default()
        };
        let (run, data, rig) = run_practice(faults, &mut person, &mut NoReport, RunData::default());
        let full = run.step(StepId(3, 3));
        assert!(full.outcome.passed() && full.retries >= 1, "{full:?}");
        assert!(run.step(StepId(3, 1)).retries >= 1);
        let start = data.start_preset.unwrap();
        assert_eq!(flash_index(start), 14, "Spank 1 is flash slot 14");
        assert!(at_start(&rig));
    }
}

#[cfg(test)]
mod diagnostics;
pub(super) mod direct_usb;

#[cfg(test)]
mod variax_position;
