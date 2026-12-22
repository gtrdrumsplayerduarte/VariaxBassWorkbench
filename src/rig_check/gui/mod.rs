//! The Rig Check wizard (#248), drawn with the shared UI library.
//!
//! **Design approval pending:** the owner approves the mockups in
//! `docs/rig-check/mockups/` before this design is final (#248).
//!
//! The runner works on a background thread. [`ChannelOperator`] passes each
//! question to the window and blocks until the person answers, so the runner
//! code is the same for the terminal, the window and the tests. Every screen
//! is keyboard accessible: Tab moves between buttons, Enter or Space presses
//! the focused one, and focus starts on the safe answer (Quit, Skip).

pub mod raster;

use crate::file_picker::{PickRequest, Picker};

use super::catalogue::{self, Risk, SaveNotice, Step, StepId};
use super::diagnostics::{
    self, Active, Choice, Control, Prompt as DiagnosticPrompt, PromptInterruption,
};
use super::history::{self, Review};
use super::record::{Mode, Outcome, RunRecord, StepRecord, plain_result};
use super::resume::{self, BlockedResume, Plan, ResumeCleanup, VERIFY_USB_CLEANUP};
use super::runner::{
    Answer, CONTROLS_NOTICE, Decision, Operator, Progress, PromptChoice, Question, ResultDecision,
    Retry,
};
use super::skip_recovery::RecoveryOffer;
use crate::session_log::Disposition;
use crate::ui::chrome::section_panel;
use crate::ui::theme::{
    self, AMBER, BG, BODY, DANGER, DIM, LINE, MUTED, OK, PANEL, RAISED, SECTION, SPACE_8, SPACE_12,
    SPACE_16, TARGET, TEXT, TITLE,
};
use eframe::egui::{self, Color32, RichText, vec2};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Text size for HEAR / SEE, readable from where the guitar is.
pub const BIG: f32 = 34.0;

/// What the runner asks the window.
#[derive(Clone, Debug)]
pub enum Prompt {
    Start(String),
    Card(StepId, Mode, Option<String>),
    Save {
        text: String,
        confirmation: String,
    },
    Instruct {
        step: StepId,
        see: String,
        hear: String,
    },
    PrepareAction {
        step: StepId,
        see: String,
        hear: String,
    },
    WatchAction(Arc<AtomicBool>, Arc<super::guided::ActionClock>),
    VariaxConnected,
    NotSeen {
        step: StepId,
        what: String,
    },
    Ask(Question),
    Progress(Progress),
    Finished(Box<StepRecord>),
    Reused(Box<StepRecord>),
    RecoveryOffers(Vec<RecoveryOffer>),
    RecoveryRefused(StepId, String),
    Done {
        run: Box<RunRecord>,
        report: String,
        path: String,
    },
}

impl Prompt {
    fn needs_reply(&self) -> bool {
        matches!(
            self,
            Prompt::Start(_)
                | Prompt::Card(..)
                | Prompt::Save { .. }
                | Prompt::PrepareAction { .. }
                | Prompt::VariaxConnected
                | Prompt::NotSeen { .. }
                | Prompt::Ask(_)
        ) || matches!(self, Prompt::Finished(record) if record.started.is_some())
    }
}

#[derive(Clone, Debug)]
pub enum Reply {
    Accept(bool),
    Decision(Decision),
    Typed(Option<String>),
    Retry(Retry),
    Answer(Answer, String),
    Continue(bool),
    Different(String),
    Repeat,
    RecoverSkipped(StepId),
}

#[derive(Default)]
struct PromptLog {
    active: Option<Active>,
    pending: Option<DiagnosticPrompt>,
    started: bool,
    closed: bool,
}

impl PromptLog {
    fn close(&mut self, local: Option<&Active>) {
        if self.closed {
            return;
        }
        self.closed = true;
        if let (Some(prompt), Some(active)) = (self.pending.take(), &self.active) {
            active.interrupted(prompt, PromptInterruption::WindowClosed);
        } else if !self.started
            && let Some(local) = local
        {
            local.interrupted(
                DiagnosticPrompt::BeforeRun,
                PromptInterruption::WindowClosed,
            );
        }
    }
}

/// The runner's side: blocks on the window's answer. A closed window
/// supplies the same safe fallback as an interrupted channel.
pub struct ChannelOperator {
    pub to_ui: Sender<Prompt>,
    pub from_ui: Receiver<Reply>,
    pub stop: Arc<AtomicBool>,
    pub repaint: Option<egui::Context>,
    diagnostic: Arc<Mutex<PromptLog>>,
    prompt_interrupted: bool,
}

impl ChannelOperator {
    pub fn send(&self, prompt: Prompt) {
        if matches!(prompt, Prompt::WatchAction(..)) {
            self.diagnostic.lock().unwrap().active = diagnostics::active();
        }
        let _ = self.to_ui.send(prompt);
        if let Some(ctx) = &self.repaint {
            ctx.request_repaint();
        }
    }

    fn request(&mut self, prompt: Prompt, kind: DiagnosticPrompt) -> Option<Reply> {
        {
            let mut log = self.diagnostic.lock().unwrap();
            if !log.closed {
                log.active = diagnostics::active();
                log.pending = Some(kind);
            }
        }
        self.send(prompt);
        let reply = self.from_ui.recv().ok();
        self.prompt_interrupted = reply.is_none();
        if self.prompt_interrupted {
            self.diagnostic.lock().unwrap().close(None);
        }
        reply
    }
}

impl Operator for ChannelOperator {
    fn begin_run_log(&mut self) -> bool {
        let mut log = self.diagnostic.lock().unwrap();
        log.started = !log.closed;
        log.started
    }

    fn take_prompt_interruption(&mut self) -> bool {
        std::mem::take(&mut self.prompt_interrupted)
    }

    fn accept_start(&mut self, notice: &str) -> bool {
        let kind =
            diagnostics::active().map_or(DiagnosticPrompt::Start, |active| active.notice_prompt());
        matches!(
            self.request(Prompt::Start(notice.into()), kind),
            Some(Reply::Accept(true))
        )
    }

    fn confirm(&mut self, step: &Step, mode: Mode, note: Option<String>) -> Decision {
        match self.card_choice(step, mode, note) {
            PromptChoice::Answer(decision) => decision,
            PromptChoice::RecoverSkipped(_) => Decision::Skip,
        }
    }

    fn card_choice(
        &mut self,
        step: &Step,
        mode: Mode,
        note: Option<String>,
    ) -> PromptChoice<Decision> {
        self.stop.store(false, Ordering::Relaxed);
        match self.request(Prompt::Card(step.id, mode, note), DiagnosticPrompt::Stage) {
            Some(Reply::RecoverSkipped(id)) => PromptChoice::RecoverSkipped(id),
            Some(Reply::Decision(decision)) => PromptChoice::Answer(decision),
            _ => PromptChoice::Answer(Decision::Skip),
        }
    }

    fn recovery_offers(&mut self, offers: Vec<RecoveryOffer>) {
        if !offers.is_empty() {
            self.send(Prompt::RecoveryOffers(offers));
        }
    }

    fn recovery_refused(&mut self, id: StepId, reason: &str) {
        self.send(Prompt::RecoveryRefused(id, reason.into()));
    }

    fn confirm_save(&mut self, notice: &SaveNotice) -> Option<String> {
        match self.request(
            Prompt::Save {
                text: notice.text(),
                confirmation: notice.confirmation.clone(),
            },
            DiagnosticPrompt::Save,
        ) {
            Some(Reply::Typed(typed)) => typed,
            _ => None,
        }
    }

    fn instruct(&mut self, step: StepId, see: &str, hear: &str) {
        self.send(Prompt::Instruct {
            step,
            see: see.into(),
            hear: hear.into(),
        });
    }

    fn prepare_action(&mut self, step: StepId, see: &str, hear: &str) -> Decision {
        match self.request(
            Prompt::PrepareAction {
                step,
                see: see.into(),
                hear: hear.into(),
            },
            DiagnosticPrompt::GuidedReady,
        ) {
            Some(Reply::Decision(decision)) => decision,
            _ => Decision::Stop,
        }
    }

    fn watch_action(
        &mut self,
        _: StepId,
        _: &str,
        clock: Arc<super::guided::ActionClock>,
    ) -> Box<dyn Fn() -> bool> {
        let advance = Arc::new(AtomicBool::new(false));
        self.send(Prompt::WatchAction(advance.clone(), clock));
        Box::new(move || advance.load(Ordering::Relaxed))
    }

    fn variax_connected(&mut self) -> bool {
        matches!(
            self.request(Prompt::VariaxConnected, DiagnosticPrompt::CableConnected),
            Some(Reply::Retry(Retry::TryAgain))
        )
    }

    fn not_seen(&mut self, step: StepId, what: &str) -> Retry {
        match self.request(
            Prompt::NotSeen {
                step,
                what: what.into(),
            },
            DiagnosticPrompt::GuidedRetry,
        ) {
            Some(Reply::Retry(retry)) => retry,
            _ => Retry::Stop,
        }
    }

    fn ask(&mut self, question: &Question) -> (Answer, String) {
        match self.request(Prompt::Ask(question.clone()), DiagnosticPrompt::Listen) {
            Some(Reply::Answer(answer, note)) => (answer, note),
            _ => (Answer::NotSure, String::new()),
        }
    }

    fn progress(&mut self, progress: Progress) {
        self.send(Prompt::Progress(progress));
    }

    fn finished(&mut self, record: &StepRecord) -> ResultDecision {
        match self.result_choice(record) {
            PromptChoice::Answer(decision) => decision,
            PromptChoice::RecoverSkipped(_) => ResultDecision::Continue,
        }
    }

    fn result_choice(&mut self, record: &StepRecord) -> PromptChoice<ResultDecision> {
        let prompt = Prompt::Finished(Box::new(record.clone()));
        if !prompt.needs_reply() {
            self.send(prompt);
            return PromptChoice::Answer(ResultDecision::Continue);
        }
        let choice = match self.request(prompt, DiagnosticPrompt::Result) {
            Some(Reply::RecoverSkipped(id)) => return PromptChoice::RecoverSkipped(id),
            Some(Reply::Continue(true)) => ResultDecision::Continue,
            Some(Reply::Different(value)) => ResultDecision::Different(value),
            Some(Reply::Repeat) => ResultDecision::Repeat,
            _ => ResultDecision::Stop,
        };
        PromptChoice::Answer(choice)
    }

    fn reused(&mut self, record: &StepRecord) {
        self.send(Prompt::Reused(Box::new(record.clone())));
    }

    fn stop_requested(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }
}

#[derive(Clone, Copy)]
enum RecoveryScreen {
    Confirm(StepId),
    Card(StepId),
}

/// The pending runner prompt and the optional read-only history view.
pub struct Wizard {
    pub mode: Option<Mode>,
    launch: Option<Launch>,
    pub prompt: Option<Prompt>,
    pub instruction: Option<(StepId, String, String)>,
    pub running: Option<StepId>,
    pub progress: Vec<StepRecord>,
    reviewing: Option<Review>,
    recovery_offers: Vec<RecoveryOffer>,
    recovery_screen: Option<RecoveryScreen>,
    recovery_refusal: Option<(StepId, String)>,
    start_accepted: Option<&'static str>,
    different_open: bool,
    activity: Option<(Progress, Instant)>,
    guided_action: Option<(Arc<AtomicBool>, Arc<super::guided::ActionClock>)>,
    slots: Option<(usize, usize)>,
    step_start: Option<Instant>,
    pub typed: String,
    pub note: String,
    pub preview: bool,
    technical: bool,
    pub saved: Option<String>,
    pub stop: Arc<AtomicBool>,
    to_runner: Option<Sender<Reply>>,
    from_runner: Option<Receiver<Prompt>>,
    diagnostic: Arc<Mutex<PromptLog>>,
    local: Option<Active>,
    focus_armed: bool,
    picker: Picker<RigPickerAction>,
    #[cfg(test)]
    next_picker: Option<crate::file_picker::PickFuture>,
}

enum RigPickerAction {
    Open {
        log: Option<Active>,
        control: Control,
    },
    Save {
        log: Option<Active>,
        report: String,
    },
}

impl Default for Wizard {
    fn default() -> Self {
        Self {
            mode: None,
            launch: None,
            prompt: None,
            instruction: None,
            running: None,
            progress: Vec::new(),
            reviewing: None,
            recovery_offers: Vec::new(),
            recovery_screen: None,
            recovery_refusal: None,
            start_accepted: None,
            different_open: false,
            activity: None,
            guided_action: None,
            slots: None,
            step_start: None,
            typed: String::new(),
            note: String::new(),
            preview: false,
            technical: false,
            saved: None,
            stop: Arc::new(AtomicBool::new(false)),
            to_runner: None,
            from_runner: None,
            diagnostic: Arc::default(),
            local: None,
            focus_armed: true,
            picker: Picker::default(),
            #[cfg(test)]
            next_picker: None,
        }
    }
}

/// Start the runner on a worker thread; `start` builds the port and sink
/// there (a practice rig is not `Send`).
pub fn spawn(
    wizard: &mut Wizard,
    ctx: &egui::Context,
    start: impl FnOnce(ChannelOperator) + Send + 'static,
) {
    let (to_ui, from_runner) = channel();
    let (to_runner, from_ui) = channel();
    let op = ChannelOperator {
        to_ui,
        from_ui,
        stop: wizard.stop.clone(),
        repaint: Some(ctx.clone()),
        diagnostic: wizard.diagnostic.clone(),
        prompt_interrupted: false,
    };
    wizard.to_runner = Some(to_runner);
    wizard.from_runner = Some(from_runner);
    std::thread::spawn(move || {
        let closed = op.diagnostic.lock().unwrap().closed;
        if !closed {
            start(op);
        }
    });
}

fn outcome_tag(outcome: &Outcome) -> (&'static str, Color32) {
    match outcome {
        Outcome::Passed => ("PASS", OK),
        Outcome::Failed(_) => ("FAIL", DANGER),
        Outcome::Stopped(_) => ("STOP", DANGER),
        Outcome::SkippedByPerson
        | Outcome::SkippedVerifiedFirmware(_)
        | Outcome::SkippedNotApplicable(_)
        | Outcome::SkippedNeeds(_)
        | Outcome::UnverifiedDevice(_) => ("SKIP", MUTED),
        Outcome::NotAuthorized(_) | Outcome::NotAvailable(_) => ("N/A", DIM),
        Outcome::NotReached => ("-", DIM),
    }
}

fn risk_colour(risk: Risk) -> Color32 {
    match risk {
        Risk::None | Risk::Read => OK,
        Risk::Live => AMBER,
        Risk::Save => DANGER,
    }
}

fn big(ui: &mut egui::Ui, label: &str, text: &str) {
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(label).size(BIG).strong().color(AMBER));
        ui.label(RichText::new(text).size(BIG).color(TEXT));
    });
}

fn button(ui: &mut egui::Ui, label: &str, enabled: bool) -> egui::Response {
    ui.add_enabled(
        enabled,
        egui::Button::new(RichText::new(label).size(SECTION)).min_size(vec2(140.0, TARGET + 8.0)),
    )
}

impl Wizard {
    fn reply(&mut self, reply: Reply) {
        if matches!(reply, Reply::Accept(true))
            && let Some(Prompt::Start(notice)) = &self.prompt
            && let Some(notice) = catalogue::accepted_start_notice(notice)
        {
            self.start_accepted = Some(notice);
        }
        let starting = match (&self.prompt, &reply) {
            (Some(Prompt::Card(step, ..)), Reply::Decision(Decision::Run))
            | (_, Reply::RecoverSkipped(step)) => Some(*step),
            _ => None,
        };
        if let Some(step) = starting {
            self.running = Some(step);
            self.activity = None;
            self.slots = None;
            self.step_start = Some(Instant::now());
        }
        if let Some(tx) = &self.to_runner {
            // Clear this prompt before the worker can install the next one.
            let mut log = self.diagnostic.lock().unwrap();
            if tx.send(reply).is_ok() {
                log.pending = None;
            }
        }
        if matches!(
            self.prompt,
            Some(Prompt::NotSeen { .. } | Prompt::PrepareAction { .. })
        ) {
            self.instruction = None;
            self.guided_action = None;
        }
        self.prompt = None;
        self.recovery_offers.clear();
        self.recovery_refusal = None;
        self.typed.clear();
        self.different_open = false;
        self.note.clear();
        self.focus_armed = true;
    }

    /// Take new prompts from the runner. Non-blocking.
    pub fn poll(&mut self) {
        let Some(rx) = &self.from_runner else {
            return;
        };
        let mut incoming = Vec::new();
        while let Ok(prompt) = rx.try_recv() {
            incoming.push(prompt);
        }
        for prompt in incoming {
            match prompt {
                Prompt::RecoveryOffers(offers) => self.recovery_offers = offers,
                Prompt::RecoveryRefused(id, reason) => {
                    self.running = None;
                    self.activity = None;
                    self.step_start = None;
                    self.recovery_refusal = Some((id, reason));
                }
                Prompt::WatchAction(advance, clock) => self.guided_action = Some((advance, clock)),
                Prompt::Progress(progress) => {
                    if !progress.guided
                        && self
                            .activity
                            .as_ref()
                            .is_some_and(|(previous, _)| previous.guided)
                    {
                        self.instruction = None;
                        self.guided_action = None;
                    }
                    if let Some((done, total, "slots")) = progress.count {
                        self.slots = Some((done, total));
                    }
                    self.activity = Some((progress, Instant::now()));
                }
                Prompt::Finished(record) => {
                    self.technical = false;
                    self.running = None;
                    self.activity = None;
                    self.step_start = None;
                    self.slots = None;
                    self.guided_action = None;
                    self.instruction = None;
                    if record.started.is_some() {
                        self.prompt = Some(Prompt::Finished(record.clone()));
                        self.focus_armed = true;
                    }
                    history::record(&mut self.progress, *record);
                }
                Prompt::Reused(record) => {
                    history::record(&mut self.progress, *record);
                }
                Prompt::Instruct { step, see, hear } => self.instruction = Some((step, see, hear)),
                other => {
                    if other.needs_reply()
                        || matches!(&other, Prompt::Done { run, .. } if run.blocked_resume.is_some())
                    {
                        self.focus_armed = true;
                    }
                    self.prompt = Some(other);
                }
            }
        }
    }

    pub fn show(&mut self, ctx: &egui::Context) {
        self.poll();
        if self.launch.as_ref().is_none_or(|launch| launch.show_modes)
            && let Some(RigPickerAction::Open { log, control }) = self
                .picker
                .take_action_if(|action| matches!(action, RigPickerAction::Open { .. }))
            && let Some(log) = log
        {
            log.control(control, Disposition::Cancelled);
        }
        if let Some((action, path)) = self.picker.poll(ctx) {
            match action {
                RigPickerAction::Open { log, control } => {
                    if let Some(launch) = &mut self.launch {
                        launch.picked(path, log.as_ref(), control);
                    }
                }
                RigPickerAction::Save { log, report } => {
                    self.saved = Some(finish_report_save(&report, log.as_ref(), path));
                }
            }
        }
        egui::TopBottomPanel::bottom("rig-check-footer")
            .resizable(false)
            .exact_height(24.0)
            .frame(
                egui::Frame::new()
                    .fill(PANEL)
                    .inner_margin(egui::Margin::symmetric(12, 4)),
            )
            .show(ctx, |ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new(format!("Build {}", crate::BUILD_NUMBER))
                            .size(12.0)
                            .color(MUTED),
                    );
                });
            });
        egui::SidePanel::left("rig-check-progress")
            .resizable(false)
            .exact_width(300.0)
            .frame(egui::Frame::new().fill(PANEL).inner_margin(SPACE_12))
            .show(ctx, |ui| self.progress_panel(ui));
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(BG).inner_margin(SPACE_16))
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| self.central(ui));
            });
    }

    const REAL_MODE_TITLE: &str = if cfg!(target_os = "windows") {
        "This computer"
    } else if cfg!(target_os = "macos") && !crate::macos_usb_available() {
        "This Mac"
    } else {
        "Real rig"
    };

    fn progress_panel(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Rig Check").size(TITLE).strong().color(TEXT));
        ui.label(
            RichText::new(match self.mode {
                Some(Mode::Practice) => "Practice: simulated devices",
                Some(Mode::Real) => Self::REAL_MODE_TITLE,
                None => "Choose a mode",
            })
            .size(BODY)
            .color(MUTED),
        );
        ui.add_space(SPACE_8);
        let can_review = self.can_review();
        egui::ScrollArea::vertical().show(ui, |ui| {
            for id in catalogue::RUN_ORDER {
                let step = catalogue::step(*id).expect("catalogue step");
                let finished = self.progress.iter().find(|r| r.id == *id);
                let (tag, colour) = match finished {
                    Some(record) if record.reused && record.outcome.passed() => ("REUSED", OK),
                    Some(record) => outcome_tag(&record.outcome),
                    None if self.running == Some(*id) => ("RUN", AMBER),
                    None => ("", DIM),
                };
                ui.horizontal(|ui| {
                    ui.add_sized(
                        vec2(40.0, 18.0),
                        egui::Label::new(RichText::new(tag).size(12.0).strong().color(colour)),
                    );
                    let title = RichText::new(format!("{} {}", id, step.title))
                        .size(12.0)
                        .color(if tag.is_empty() { DIM } else { TEXT });
                    if finished.is_some() && can_review {
                        let active = matches!(&self.prompt, Some(Prompt::Finished(record)) if record.id == *id);
                        if ui.add(egui::Button::new(title).truncate().selected(
                            self.reviewing == Some(Review::Result(*id)) || (self.reviewing.is_none() && active)
                        )).clicked() {
                            if let Some(log) = &self.local {
                                log.control_value(Control::ReviewResult, Disposition::Applied, None, None, Some(*id));
                            }
                            self.reviewing = (!active).then_some(Review::Result(*id));
                            self.focus_armed = true;
                        }
                    } else {
                        ui.add(egui::Label::new(title).truncate());
                    }
                });
            }
        });
    }

    fn run_position(&self, id: StepId) -> Option<(usize, usize)> {
        let mut position = None;
        let mut total = 0;
        for &candidate in catalogue::RUN_ORDER {
            let step = catalogue::step(candidate).expect("catalogue step");
            if step.not_in_this_version.is_some()
                || (self.mode == Some(Mode::Real)
                    && crate::offline_device_notice().is_some()
                    && step.needs_device_approval())
            {
                continue;
            }
            // Count an offered card even if the person skipped it or the
            // step discovered it was inapplicable after it started.
            if self.progress.iter().any(|record| {
                record.id == candidate
                    && record.started.is_none()
                    && matches!(
                        record.outcome,
                        Outcome::SkippedVerifiedFirmware(_)
                            | Outcome::SkippedNotApplicable(_)
                            | Outcome::SkippedNeeds(_)
                            | Outcome::NotAuthorized(_)
                            | Outcome::NotAvailable(_)
                            | Outcome::UnverifiedDevice(_)
                    )
            }) {
                continue;
            }
            total += 1;
            if candidate == id {
                position = Some(total);
            }
        }
        position.map(|position| (position, total))
    }

    fn step_heading(&self, ui: &mut egui::Ui, id: StepId, phase: Option<&str>) {
        ui.horizontal(|ui| {
            if let Some((position, total)) = self.run_position(id) {
                ui.label(
                    RichText::new(format!("Step {position} of {total}"))
                        .size(SECTION)
                        .strong()
                        .color(TEXT),
                );
            }
            if let Some(phase) = phase {
                ui.label(RichText::new(phase).size(SECTION).color(MUTED));
            }
        });
        ui.label(
            RichText::new(format!("Catalogue ID {id}"))
                .size(BODY)
                .color(MUTED),
        );
    }

    fn focus_once(&mut self, response: &egui::Response) {
        if self.focus_armed {
            response.request_focus();
            self.focus_armed = false;
        }
    }

    fn can_review(&self) -> bool {
        self.recovery_screen.is_none()
            && (matches!(self.prompt, Some(Prompt::Card(..) | Prompt::Finished(_)))
                || matches!(&self.prompt, Some(Prompt::Done { run, .. }) if run.blocked_resume.is_none()))
    }

    fn back_target(&self) -> Option<Review> {
        if self.recovery_screen.is_some() {
            return None;
        }
        let anchor = match self.reviewing {
            Some(Review::Start) => return None,
            Some(Review::Result(id)) => Some(id),
            None => match &self.prompt {
                Some(Prompt::Finished(record)) => Some(record.id),
                Some(Prompt::Card(..)) => None,
                _ => return None,
            },
        };
        history::back(&self.progress, anchor, self.start_accepted.is_some())
    }

    fn log_decision(&self, prompt: DiagnosticPrompt, choice: Choice) {
        diagnostics::ui(
            self.diagnostic.lock().unwrap().active.as_ref(),
            prompt,
            choice,
        );
    }

    fn go_back(&mut self) {
        if let Some(target) = self.back_target() {
            self.log_decision(DiagnosticPrompt::History, Choice::Back);
            self.reviewing = Some(target);
            self.focus_armed = true;
        }
    }

    fn review_navigation(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let resume = button(ui, "Return to current step", true).on_hover_text("Continue (C)");
            self.focus_once(&resume);
            let back = button(ui, "Back", self.back_target().is_some());
            if resume.clicked()
                || ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::C))
            {
                if let Some(log) = &self.local {
                    log.control(Control::ReturnToCurrentStep, Disposition::Applied);
                }
                self.reviewing = None;
                self.focus_armed = true;
            } else if back.clicked() {
                self.go_back();
            }
        });
    }

    fn log_open_skipped(&self, id: StepId, disposition: Disposition) {
        if let Some(log) = self.diagnostic.lock().unwrap().active.as_ref() {
            log.control_value(Control::OpenSkippedCheck, disposition, None, None, Some(id));
        }
    }

    fn pending_step(&self) -> Option<StepId> {
        match &self.prompt {
            Some(Prompt::Card(id, ..)) => Some(*id),
            Some(Prompt::Finished(record)) => Some(record.id),
            _ => None,
        }
    }

    fn recovery_confirmation(&mut self, ui: &mut egui::Ui, id: StepId) {
        let step = catalogue::step(id).expect("recovery offer names a catalogue step");
        section_panel(ui, "Run skipped check?", |ui| {
            ui.label(format!("Step {id} · {}", step.title));
            if let Some(current) = self.pending_step() {
                ui.label(format!(
                    "After the result, Continue returns to step {current}."
                ));
            }
        });
        ui.add_space(SPACE_16);
        ui.horizontal(|ui| {
            let keep = button(ui, "Keep it skipped", true);
            self.focus_once(&keep);
            if keep.clicked()
                || ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
            {
                self.log_open_skipped(id, Disposition::Cancelled);
                self.recovery_screen = None;
                self.focus_armed = true;
            } else if button(ui, "Open check card", true).clicked() {
                self.log_open_skipped(id, Disposition::Applied);
                self.recovery_screen = Some(RecoveryScreen::Card(id));
                self.focus_armed = true;
            }
        });
    }

    fn central(&mut self, ui: &mut egui::Ui) {
        if self.mode.is_none() {
            if let Some(launch) = &mut self.launch
                && !launch.show_modes
            {
                let picker = &mut self.picker;
                let repaint = ui.ctx().clone();
                #[cfg(test)]
                let next_picker = &mut self.next_picker;
                self.mode = launch.show(ui, self.local.as_ref(), |dir, log, control| {
                    let request = PickRequest::OpenRigReport(dir.to_path_buf());
                    let started = picker.start(RigPickerAction::Open { log, control }, || {
                        #[cfg(test)]
                        {
                            next_picker
                                .take()
                                .unwrap_or_else(|| Box::pin(std::future::pending()))
                        }
                        #[cfg(not(test))]
                        {
                            request.native()
                        }
                    });
                    #[cfg(test)]
                    let _ = request;
                    if started {
                        repaint.request_repaint();
                    }
                    started
                });
                return;
            }
            ui.label(
                RichText::new("Welcome to Rig Check")
                    .size(TITLE)
                    .strong()
                    .color(TEXT),
            );
            let description = if cfg!(target_os = "windows") {
                concat!(
                    "Practice uses simulated devices. This computer runs computer-only checks. ",
                    "The Windows connection isn't available in this version yet."
                )
            } else if cfg!(target_os = "macos") && !crate::macos_usb_available() {
                concat!(
                    "Practice uses simulated devices. This Mac runs computer-only checks. ",
                    "The Mac connection isn't available in this version yet"
                )
            } else {
                "Practice uses simulated devices. Real rig uses the connected PODxt Live and Variax. Each device step waits for you to choose Run."
            };
            ui.label(RichText::new(description).size(BODY).color(TEXT));
            ui.add_space(SPACE_16);
            ui.horizontal(|ui| {
                let practice = button(ui, "Practice", true);
                self.focus_once(&practice);
                if practice.clicked() {
                    self.choose_mode(Mode::Practice);
                }
                if button(ui, Self::REAL_MODE_TITLE, true).clicked() {
                    self.choose_mode(Mode::Real);
                }
            });
            return;
        }
        if self.reviewing.is_some()
            || matches!(&self.prompt, Some(Prompt::Finished(record)) if record.recovered_skip)
        {
            ui.input_mut(|input| {
                input.events.retain(|event| {
                    !matches!(
                        event,
                        egui::Event::Key {
                            key: egui::Key::Enter | egui::Key::Space | egui::Key::R,
                            pressed: true,
                            repeat: true,
                            ..
                        }
                    )
                })
            });
        }
        if let Some(screen) = self.recovery_screen {
            match screen {
                RecoveryScreen::Confirm(id) => {
                    ui.push_id("skip-confirmation", |ui| self.recovery_confirmation(ui, id))
                }
                RecoveryScreen::Card(id) => ui.push_id("skip-card", |ui| {
                    self.card(ui, id, self.mode.unwrap(), None)
                }),
            };
            return;
        }
        if !self.different_open
            && self.back_target().is_some()
            && ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Backspace))
        {
            self.go_back();
        }
        match self.reviewing {
            Some(Review::Start) => {
                section_panel(ui, "Start notice (accepted)", |ui| {
                    ui.label(
                        RichText::new(self.start_accepted.unwrap_or_default())
                            .size(BODY + 1.0)
                            .color(TEXT),
                    );
                });
                ui.add_space(SPACE_16);
                self.review_navigation(ui);
                return;
            }
            Some(Review::Result(id)) => {
                if let Some(record) = self.progress.iter().find(|record| record.id == id).cloned() {
                    self.result(ui, &record, false);
                    return;
                }
            }
            None => {}
        }
        if let Some((step, see, hear)) = self.instruction.clone()
            && self.prompt.is_none()
        {
            self.step_heading(ui, step, Some("In progress"));
            ui.add_space(SPACE_12);
            big(ui, "SEE ", &see);
            ui.add_space(SPACE_12);
            big(ui, "HEAR ", &hear);
            ui.add_space(SPACE_16);
            self.live_progress(ui);
            if let Some((_, clock)) = &self.guided_action {
                self.action_time(ui, clock, &see);
            }
            ui.label(
                RichText::new(
                    "Rig Check advances when it sees the change. You can also press Continue to check what was seen.",
                )
                .size(BODY)
                .color(MUTED),
            );
            ui.horizontal(|ui| {
                if let Some((advance, _)) = &self.guided_action {
                    let pending = !advance.load(Ordering::Relaxed);
                    if button(ui, "Continue", pending).clicked() {
                        advance.store(true, Ordering::Relaxed);
                        self.log_decision(DiagnosticPrompt::GuidedAdvance, Choice::Continue);
                    }
                }
                if button(ui, "Stop", true).clicked() && !self.stop.swap(true, Ordering::Relaxed) {
                    self.log_decision(DiagnosticPrompt::Stop, Choice::Stop);
                }
            });
            return;
        }
        if let Some((id, reason)) = &self.recovery_refusal {
            ui.label(RichText::new(format!("Step {id} remains skipped. {reason}")).color(AMBER));
        }
        match self.prompt.clone() {
            None => self.waiting(ui),
            Some(Prompt::Start(notice)) => self.start_notice(ui, &notice),
            Some(Prompt::Card(id, mode, note)) => self.card(ui, id, mode, note.as_deref()),
            Some(Prompt::Save { text, confirmation }) => self.save(ui, &text, &confirmation),
            Some(Prompt::PrepareAction { step, see, hear }) => {
                self.prepare_action(ui, step, &see, &hear)
            }
            Some(Prompt::VariaxConnected) => {
                if let Some(step) = self.running {
                    self.step_heading(ui, step, None);
                }
                ui.label(
                    RichText::new("No guitar answered. Is a Variax connected by its VDI cable?")
                        .size(TITLE)
                        .color(TEXT),
                );
                ui.horizontal(|ui| {
                    let absent = button(ui, "No Variax", true);
                    self.focus_once(&absent);
                    if absent.clicked() {
                        self.reply(Reply::Retry(Retry::Skip));
                    } else if button(ui, "Try again", true).clicked() {
                        self.reply(Reply::Retry(Retry::TryAgain));
                    }
                });
            }
            Some(Prompt::NotSeen { step, what }) => self.not_seen(ui, step, &what),
            Some(Prompt::Ask(question)) => self.question(ui, &question),
            Some(Prompt::Finished(record)) => self.result(ui, &record, true),
            Some(Prompt::Done { run, report, path }) => {
                if let Some(blocked) = &run.blocked_resume {
                    self.blocked_resume(ui, &run, blocked, &report, &path);
                } else {
                    self.summary(ui, &run, &report, &path);
                }
            }
            Some(_) => {}
        }
    }

    fn choose_mode(&mut self, mode: Mode) {
        if let Some(log) = &self.local {
            log.control_value(Control::Mode, Disposition::Accepted, Some(mode), None, None);
        }
        self.mode = Some(mode);
    }

    fn toggle_preview(&mut self) {
        self.preview = !self.preview;
        if let Some(log) = &self.local {
            log.control_value(
                Control::PreviewReport,
                Disposition::Applied,
                None,
                Some(self.preview),
                None,
            );
        }
    }

    fn blocked_resume(
        &mut self,
        ui: &mut egui::Ui,
        run: &RunRecord,
        blocked: &BlockedResume,
        report: &str,
        path: &str,
    ) {
        ui.label(
            RichText::new(BlockedResume::TITLE)
                .size(TITLE)
                .strong()
                .color(DANGER),
        );
        for line in blocked.lines() {
            ui.label(RichText::new(line).size(BODY));
        }
        if !matches!(run.resume_cleanup, Some(ResumeCleanup::Released)) {
            let status = run.resume_cleanup_error().map_or_else(
                || "USB release could not be verified.".into(),
                |error| format!("USB cleanup failed: {error}"),
            );
            ui.label(RichText::new(status).color(DANGER));
            ui.label(VERIFY_USB_CLEANUP);
            ui.label(format!("Working report: {path}"));
            ui.add_space(SPACE_16);
            let open = button(
                ui,
                if self.preview {
                    "Hide report"
                } else {
                    "Open report"
                },
                true,
            );
            self.focus_once(&open);
            if open.clicked() {
                self.toggle_preview();
            }
            if self.preview {
                ui.monospace(report.split("\nSTEPS\n").next().unwrap_or(report));
            }
            return;
        }
        if let Some(cleanup) = run.rig_state.strip_prefix(&blocked.reason)
            && !cleanup.trim().is_empty()
        {
            ui.label(cleanup.trim());
        }
        ui.label(format!("Working report: {path}"));
        ui.add_space(SPACE_16);
        ui.push_id("blocked-resume", |ui| {
            ui.horizontal(|ui| {
                let open = button(ui, "Open source report", true);
                self.focus_once(&open);
                if open.clicked() {
                    self.leave_blocked_resume(false);
                } else if button(ui, "Start fresh", true).clicked() {
                    self.leave_blocked_resume(true);
                }
            });
        });
    }

    fn leave_blocked_resume(&mut self, start_fresh: bool) {
        let Some(mut launch) = self.launch.take() else {
            return;
        };
        launch.show_modes = false;
        launch.selected = None;
        launch.preview = None;
        launch.error = None;
        launch.text = None;
        let mut mode = None;
        if start_fresh {
            if let Some(log) = &self.local {
                log.control(Control::StartFresh, Disposition::Accepted);
            }
            launch.report = None;
            mode = self.mode;
        } else if let Some(path) = launch.report.take() {
            let log = self.local.as_ref().map(Active::child);
            if let Some(log) = &log {
                log.control(Control::OpenSourceReport, Disposition::Accepted);
            }
            launch.open(path, log.as_ref(), Control::OpenSourceReport);
        }
        *self = Self {
            launch: Some(launch),
            mode,
            local: self.local.take(),
            ..Self::default()
        };
    }

    fn result(&mut self, ui: &mut egui::Ui, record: &StepRecord, awaiting: bool) {
        let (_, colour) = outcome_tag(&record.outcome);
        let phase = if record.recovered_skip {
            "Recovered check result".into()
        } else if let Some(attempt) = record.attempt.filter(|attempt| *attempt > 1) {
            format!("Result · attempt {attempt}")
        } else {
            "Result".into()
        };
        self.step_heading(ui, record.id, Some(&phase));
        ui.label(
            RichText::new(&record.title)
                .size(TITLE + 6.0)
                .strong()
                .color(TEXT),
        );
        ui.label(
            RichText::new(if record.reused {
                "Reused from the source report"
            } else {
                record.outcome.label()
            })
            .size(SECTION)
            .strong()
            .color(colour),
        );
        let lines = record.result_lines();
        if !lines.is_empty() {
            ui.add_space(SPACE_8);
            section_panel(ui, "What Rig Check found", |ui| {
                for line in &lines {
                    ui.label(RichText::new(line).size(SECTION).color(TEXT));
                }
            });
        }
        self.technical_toggle(ui, std::iter::once(record));
        ui.add_space(SPACE_16);
        if awaiting && self.different_open {
            ui.label("Type exactly what the device shows.");
            let field = ui.text_edit_singleline(&mut self.typed);
            self.focus_once(&field);
            let enter = (field.has_focus() || field.lost_focus())
                && ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
            ui.horizontal(|ui| {
                let enabled = !self.typed.is_empty();
                if button(ui, "Record difference", enabled).clicked() || (enabled && enter) {
                    self.reply(Reply::Different(self.typed.clone()));
                } else if button(ui, "Cancel", true).clicked() {
                    self.log_difference(Disposition::Cancelled);
                    self.different_open = false;
                    self.typed.clear();
                    self.focus_armed = true;
                }
            });
        } else if awaiting {
            ui.horizontal_wrapped(|ui| {
                let next = button(ui, "Continue", true);
                self.focus_once(&next);
                let different = record.outcome.passed()
                    && record.look.is_some()
                    && button(ui, "Different…", true).clicked();
                let repeat = record.can_repeat() && button(ui, "Repeat this step", true).clicked();
                let stop = button(ui, "Stop", true);
                let back = button(ui, "Back", self.back_target().is_some());
                if back.clicked() {
                    self.go_back();
                } else if different {
                    self.log_difference(Disposition::Accepted);
                    self.different_open = true;
                    self.focus_armed = true;
                } else if repeat {
                    self.reply(Reply::Repeat);
                } else if next.clicked() {
                    self.reply(Reply::Continue(true));
                } else if stop.clicked() {
                    self.reply(Reply::Continue(false));
                }
            });
        } else {
            if record.can_retry_save_preflight() {
                ui.label("No upload or store was sent. After the run ends, reopen its report to start a checked continuation at step 5.1.");
            }
            if let Some(current) = self.pending_step() {
                ui.label(format!(
                    "Reviewing step {} · current step {current}",
                    record.id
                ));
            }
            self.review_navigation(ui);
            if let Some(offer) = self
                .recovery_offers
                .iter()
                .find(|offer| offer.id == record.id)
            {
                if let Some(reason) = &offer.refusal {
                    ui.label(format!("Run skipped check unavailable. {reason}"));
                } else if button(ui, "Run skipped check", true).clicked() {
                    self.log_open_skipped(record.id, Disposition::Accepted);
                    self.recovery_screen = Some(RecoveryScreen::Confirm(record.id));
                    self.focus_armed = true;
                }
            }
        }
    }

    fn log_difference(&self, disposition: Disposition) {
        if let Some(log) = self.diagnostic.lock().unwrap().active.as_ref() {
            log.control(Control::ReportDifference, disposition);
        }
    }

    fn technical_toggle<'a>(
        &mut self,
        ui: &mut egui::Ui,
        records: impl IntoIterator<Item = &'a StepRecord>,
    ) {
        let label = if self.technical {
            "Hide technical details"
        } else {
            "Show technical details"
        };
        if button(ui, label, true).clicked() {
            self.technical = !self.technical;
            if let Some(log) = &self.local {
                log.control_value(
                    Control::TechnicalDetails,
                    Disposition::Applied,
                    None,
                    Some(self.technical),
                    None,
                );
            }
        }
        if self.technical {
            egui::ScrollArea::vertical()
                .id_salt("technical-comparisons")
                .max_height(260.0)
                .show(ui, |ui| {
                    for record in records {
                        ui.label(
                            RichText::new(format!("Step {} · {}", record.id, record.title))
                                .strong(),
                        );
                        for line in record.technical_lines() {
                            ui.monospace(line);
                        }
                    }
                });
        }
    }

    fn waiting(&mut self, ui: &mut egui::Ui) {
        match self.running {
            Some(step) => {
                let title = catalogue::step(step).map_or("", |s| s.title);
                self.step_heading(ui, step, Some("Running"));
                ui.label(RichText::new(title).size(TITLE).color(TEXT));
                self.live_progress(ui);
                if !catalogue::step(step).is_some_and(|s| s.kind == catalogue::Kind::Computer) {
                    ui.label(RichText::new(CONTROLS_NOTICE).size(BODY).color(TEXT));
                }
                ui.label(RichText::new("Stop asks the step to finish its current read and put the rig back. A save that has started is always completed and checked.").size(BODY).color(MUTED));
                if button(ui, "Stop", true).clicked() && !self.stop.swap(true, Ordering::Relaxed) {
                    self.log_decision(DiagnosticPrompt::Stop, Choice::Stop);
                }
            }
            None => {
                if let Some((progress, _)) = &self.activity {
                    ui.label(
                        RichText::new(plain_result(&progress.action))
                            .size(SECTION)
                            .color(TEXT),
                    );
                } else {
                    ui.label(RichText::new("Preparing…").size(TITLE).color(MUTED));
                }
            }
        }
    }

    fn action_time(&self, ui: &mut egui::Ui, clock: &super::guided::ActionClock, see: &str) {
        let elapsed = clock.elapsed();
        let ready = clock.ready_duration();
        let left = ready.saturating_sub(elapsed);
        let seconds =
            |duration: Duration| duration.as_secs() + u64::from(duration.subsec_nanos() > 0);
        if left.is_zero() {
            big(ui, "NOW ", see);
            let window = super::guided::ACTION_WINDOW;
            let left = window.saturating_sub(elapsed.saturating_sub(ready));
            ui.add(
                egui::ProgressBar::new(left.as_secs_f32() / window.as_secs_f32())
                    .text(format!("{} s left to act", seconds(left))),
            );
        } else {
            big(ui, "GET READY ", &format!("{} s", seconds(left)));
            if button(ui, "+10 seconds", true).clicked() {
                clock.add_ten_seconds();
                self.log_decision(DiagnosticPrompt::GuidedAdvance, Choice::Extend);
            }
        }
        if let Some(seen) = clock.observation() {
            ui.label(
                RichText::new(format!("Seen: {seen}"))
                    .size(SECTION)
                    .color(TEXT),
            );
        }
    }

    fn live_progress(&self, ui: &mut egui::Ui) {
        self.live_progress_at(ui, Instant::now());
    }

    fn live_progress_at(&self, ui: &mut egui::Ui, now: Instant) {
        if let Some((progress, updated)) = &self.activity {
            ui.label(
                RichText::new(plain_result(&progress.action))
                    .size(SECTION)
                    .strong()
                    .color(TEXT),
            );
            if let Some((done, total, units)) = progress.count {
                ui.add(
                    egui::ProgressBar::new(done as f32 / total as f32)
                        .text(format!("{done} of {total} {units}")),
                );
            } else {
                ui.spinner();
            }
            if let Some((done, total)) = self.slots
                && !matches!(progress.count, Some((_, _, "slots")))
            {
                ui.label(format!("{done} of {total} slots verified"));
            }
            if let Some(limit) = progress.wait {
                let left = limit.saturating_sub(now.saturating_duration_since(*updated));
                let seconds = left.as_secs() + u64::from(left.subsec_nanos() > 0);
                ui.label(
                    RichText::new(format!("{seconds} s left"))
                        .size(SECTION)
                        .color(TEXT),
                );
            }
        } else {
            ui.spinner();
        }
        if let Some(started) = self.step_start {
            let elapsed = now.saturating_duration_since(started).as_secs();
            ui.label(format!("Elapsed {:02}:{:02}", elapsed / 60, elapsed % 60));
        }
        ui.ctx().request_repaint_after(Duration::from_millis(250));
    }

    fn start_notice(&mut self, ui: &mut egui::Ui, notice: &str) {
        section_panel(ui, "Before you start", |ui| {
            ui.label(RichText::new(notice).size(BODY + 1.0).color(TEXT));
        });
        ui.add_space(SPACE_16);
        ui.horizontal(|ui| {
            let quit = button(ui, "Quit", true);
            self.focus_once(&quit);
            if quit.clicked() {
                self.reply(Reply::Accept(false));
            }
            if button(ui, "Accept and continue", true).clicked() {
                self.reply(Reply::Accept(true));
            }
        });
    }

    fn card(&mut self, ui: &mut egui::Ui, id: StepId, mode: Mode, note: Option<&str>) {
        let step = catalogue::step(id).expect("catalogue step");
        let recovery = matches!(self.recovery_screen, Some(RecoveryScreen::Card(_)));
        self.step_heading(ui, id, recovery.then_some("Recover skipped check"));
        ui.label(
            RichText::new(step.title)
                .size(TITLE + 6.0)
                .strong()
                .color(TEXT),
        );
        ui.add_space(SPACE_8);
        section_panel(ui, "What it does", |ui| {
            ui.label(RichText::new(step.does).size(BODY + 1.0).color(TEXT));
            ui.label(
                RichText::new(format!("You do: {}", step.you_do))
                    .size(BODY)
                    .color(MUTED),
            );
            if let Some(note) = note {
                ui.label(RichText::new(note).size(SECTION).color(TEXT));
            }
            if let Some(note) = step.starting_buffer_note() {
                ui.label(RichText::new(note).size(BODY).color(TEXT));
            }
        });
        ui.add_space(SPACE_8);
        section_panel(ui, "What you'll see and hear", |ui| {
            big(ui, "SEE ", step.see);
            big(ui, "HEAR ", step.hear);
        });
        ui.add_space(SPACE_8);
        section_panel(ui, "Risk", |ui| {
            ui.label(
                RichText::new(format!(
                    "{} · gate {} · needs {}",
                    step.risk.label(),
                    step.gate_labels(),
                    if step.needs.is_empty() {
                        "nothing".to_string()
                    } else {
                        step.needs
                            .iter()
                            .map(ToString::to_string)
                            .collect::<Vec<_>>()
                            .join(", ")
                    }
                ))
                .size(SECTION)
                .strong()
                .color(risk_colour(step.risk)),
            );
            ui.label(
                RichText::new(format!(
                    "Records: {}\nEvidence source: {}\n{}",
                    step.evidence,
                    step.proof,
                    step.failure_rule.description()
                ))
                .size(BODY)
                .color(MUTED),
            );
            if mode == Mode::Practice {
                ui.label(
                    RichText::new("Practice: simulated devices, nothing is sent to your rig.")
                        .size(BODY)
                        .color(OK),
                );
            }
        });
        ui.add_space(SPACE_16);
        ui.horizontal(|ui| {
            let skip = button(ui, "Skip  (S)", true);
            self.focus_once(&skip);
            let label = if catalogue::asks_for_action(id) {
                "Start  (R)"
            } else {
                "Run  (R)"
            };
            let run = button(ui, label, true);
            let stop = !recovery && button(ui, "Stop the run  (Q)", true).clicked();
            let back = !recovery && button(ui, "Back", self.back_target().is_some()).clicked();
            let (run_key, skip_key, stop_key, enter) = ui.input(|i| {
                let run_key = i.events.iter().any(|event| {
                    matches!(
                        event,
                        egui::Event::Key {
                            key: egui::Key::R,
                            pressed: true,
                            repeat: false,
                            modifiers: egui::Modifiers::NONE,
                            ..
                        }
                    )
                });
                (
                    run_key,
                    i.key_pressed(egui::Key::S),
                    i.key_pressed(egui::Key::Q),
                    i.key_pressed(egui::Key::Enter),
                )
            });
            let run_clicked =
                run.clicked_by(egui::PointerButton::Primary) || (run.clicked() && !enter);
            let escape = recovery
                && ui
                    .input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
            if back {
                self.go_back();
            } else if skip.clicked() || skip_key || escape {
                if recovery {
                    self.log_open_skipped(id, Disposition::Cancelled);
                    self.recovery_screen = None;
                    self.reviewing = None;
                    self.focus_armed = true;
                } else {
                    self.reply(Reply::Decision(Decision::Skip));
                }
            } else if run_clicked || run_key {
                if recovery {
                    self.recovery_screen = None;
                    self.reviewing = None;
                    self.reply(Reply::RecoverSkipped(id));
                } else {
                    self.reply(Reply::Decision(Decision::Run));
                }
            } else if !recovery && (stop || stop_key) {
                self.reply(Reply::Decision(Decision::Stop));
            }
        });
        ui.label(
            RichText::new("Nothing runs until you choose Run. Skip is the default.")
                .size(BODY)
                .color(MUTED),
        );
    }

    fn save(&mut self, ui: &mut egui::Ui, text: &str, confirmation: &str) {
        if let Some(step) = self.running {
            self.step_heading(ui, step, None);
        }
        ui.label(
            RichText::new("This step saves to your device")
                .size(TITLE + 4.0)
                .strong()
                .color(DANGER),
        );
        egui::Frame::new()
            .fill(RAISED)
            .stroke(egui::Stroke::new(2.0_f32, DANGER))
            .corner_radius(8)
            .inner_margin(SPACE_16)
            .show(ui, |ui| {
                ui.label(RichText::new(text).size(BODY + 1.0).color(TEXT));
            });
        ui.add_space(SPACE_12);
        ui.label(
            RichText::new(format!("Type {confirmation} to save:"))
                .size(SECTION)
                .color(TEXT),
        );
        let field = ui.add(
            egui::TextEdit::singleline(&mut self.typed)
                .desired_width(360.0)
                .font(egui::TextStyle::Monospace),
        );
        let _ = field;
        ui.add_space(SPACE_8);
        ui.horizontal(|ui| {
            let skip = button(ui, "Skip", true);
            self.focus_once(&skip);
            if skip.clicked() {
                self.reply(Reply::Typed(None));
            }
            let matches = self.typed == confirmation;
            if button(ui, "Save", matches)
                .on_disabled_hover_text("Type the confirmation exactly first.")
                .clicked()
            {
                let typed = self.typed.clone();
                self.reply(Reply::Typed(Some(typed)));
            }
        });
    }

    fn prepare_action(&mut self, ui: &mut egui::Ui, step: StepId, see: &str, hear: &str) {
        self.step_heading(ui, step, None);
        ui.label(RichText::new("Get ready").size(TITLE).color(TEXT));
        big(ui, "SEE ", see);
        big(ui, "HEAR ", hear);
        ui.label("Press OK when you’re ready. A short countdown tells you when to start.");
        ui.horizontal(|ui| {
            let ready = button(ui, "OK", true);
            self.focus_once(&ready);
            if ready.clicked() {
                self.reply(Reply::Decision(Decision::Run));
            } else if button(ui, "Skip", true).clicked() {
                self.reply(Reply::Decision(Decision::Skip));
            } else if button(ui, "Stop", true).clicked() {
                self.reply(Reply::Decision(Decision::Stop));
            }
        });
    }

    fn not_seen(&mut self, ui: &mut egui::Ui, step: StepId, what: &str) {
        self.step_heading(ui, step, None);
        ui.label(
            RichText::new("Didn't see it")
                .size(TITLE + 4.0)
                .strong()
                .color(AMBER),
        );
        ui.label(RichText::new(what).size(BODY + 1.0).color(TEXT));
        ui.add_space(SPACE_12);
        ui.horizontal(|ui| {
            let skip = button(ui, "Skip", true);
            self.focus_once(&skip);
            if skip.clicked() {
                self.reply(Reply::Retry(Retry::Skip));
            }
            if button(ui, "Try again", true).clicked() {
                self.reply(Reply::Retry(Retry::TryAgain));
            }
            if button(ui, "Stop", true).clicked() {
                self.reply(Reply::Retry(Retry::Stop));
            }
        });
    }

    fn question(&mut self, ui: &mut egui::Ui, question: &Question) {
        self.step_heading(ui, question.step, Some("Listen"));
        ui.label(
            RichText::new(&question.text)
                .size(BIG - 8.0)
                .strong()
                .color(TEXT),
        );
        ui.add_space(SPACE_8);
        section_panel(ui, "Already proven by the byte checks", |ui| {
            for line in &question.verified_by_bytes {
                ui.label(RichText::new(format!("• {line}")).size(BODY).color(MUTED));
            }
        });
        ui.add_space(SPACE_8);
        ui.label(RichText::new("Note (optional)").size(BODY).color(MUTED));
        ui.add(egui::TextEdit::singleline(&mut self.note).desired_width(520.0));
        ui.add_space(SPACE_8);
        ui.horizontal(|ui| {
            let unsure = button(ui, "Not sure", true);
            self.focus_once(&unsure);
            let mut answer = None;
            if button(ui, "Yes", true).clicked() {
                answer = Some(Answer::Yes);
            }
            if button(ui, "No", true).clicked() {
                answer = Some(Answer::No);
            }
            if unsure.clicked() {
                answer = Some(Answer::NotSure);
            }
            if let Some(answer) = answer {
                let note = self.note.clone();
                self.reply(Reply::Answer(answer, note));
            }
        });
    }

    fn start_new_after_summary(&mut self) {
        if let Some(log) = &self.local {
            log.control(Control::StartNew, Disposition::Accepted);
        }
        let launch = self.launch.take().map(|launch| Launch {
            dir: launch.dir,
            legacy_dir: launch.legacy_dir,
            requested_mode: None,
            show_modes: true,
            report: None,
            preview: None,
            selected: None,
            error: None,
            text: None,
        });
        *self = Self {
            launch,
            local: self.local.take(),
            ..Self::default()
        };
    }

    fn summary(&mut self, ui: &mut egui::Ui, run: &RunRecord, report: &str, path: &str) {
        ui.label(
            RichText::new("Rig Check finished")
                .size(TITLE + 6.0)
                .strong()
                .color(TEXT),
        );
        ui.label(
            RichText::new(&run.rig_description)
                .size(SECTION)
                .color(TEXT),
        );
        ui.label(
            RichText::new(format!(
                "{} passed · {} failed · {} skipped · {} not authorized or not available",
                run.count("passed"),
                run.count("failed"),
                run.count("skipped")
                    + run.count("skipped_verified_firmware")
                    + run.count("skipped_not_applicable")
                    + run.count("skipped_needs")
                    + run.count("unverified_device"),
                run.count("not_authorized") + run.count("not_available")
            ))
            .size(SECTION)
            .color(TEXT),
        );
        if let Some(source) = &run.continued_from {
            section_panel(ui, "Continuation", |ui| {
                ui.label(format!("Source report: {source}"));
                for line in &run.continuation {
                    ui.label(line);
                }
            });
        }
        let mismatches: Vec<_> = run.look_mismatches().collect();
        if !mismatches.is_empty() {
            section_panel(ui, "Display mismatches", |ui| {
                for mismatch in mismatches {
                    ui.label(RichText::new(mismatch).size(SECTION).color(DANGER));
                }
            });
        }
        let differences: Vec<_> = run.report_differences().collect();
        if !differences.is_empty() {
            section_panel(ui, "Differences to review", |ui| {
                for difference in differences {
                    ui.label(difference);
                }
            });
        }
        section_panel(ui, "Your rig", |ui| {
            ui.label(
                RichText::new(plain_result(&run.rig_state))
                    .size(BODY + 1.0)
                    .color(TEXT),
            );
        });
        ui.add_space(SPACE_8);
        ui.label(
            RichText::new(format!(
                "The report is kept at {path} (rewritten after every step)."
            ))
            .size(BODY)
            .color(MUTED),
        );
        let mut start_new = false;
        ui.horizontal_wrapped(|ui| {
            let preview = button(
                ui,
                if self.preview {
                    "Hide results"
                } else {
                    "Preview results"
                },
                true,
            );
            self.focus_once(&preview);
            if preview.clicked() {
                self.toggle_preview();
            }
            if button(ui, "Save report…", true).clicked() {
                let log = self.local.as_ref().map(Active::child);
                let action = RigPickerAction::Save {
                    log: log.clone(),
                    report: report.into(),
                };
                let started = self.picker.start(action, || {
                    #[cfg(test)]
                    {
                        self.next_picker
                            .take()
                            .unwrap_or_else(|| Box::pin(std::future::pending()))
                    }
                    #[cfg(not(test))]
                    {
                        PickRequest::SaveRigReport.native()
                    }
                });
                if let Some(log) = &log {
                    log.control(
                        Control::SaveReport,
                        if started {
                            Disposition::Accepted
                        } else {
                            Disposition::Blocked
                        },
                    );
                }
                if started {
                    ui.ctx().request_repaint();
                }
            }
            start_new = button(ui, "Start new", !self.picker.is_open()).clicked();
        });
        if start_new {
            self.start_new_after_summary();
            return;
        }
        if let Some(saved) = &self.saved {
            ui.label(RichText::new(saved).size(BODY).color(OK));
        }
        self.technical_toggle(
            ui,
            run.steps
                .iter()
                .chain(&run.prior_attempts)
                .filter(|record| record.started.is_some()),
        );
        if self.preview {
            egui::Frame::new()
                .fill(PANEL)
                .stroke(egui::Stroke::new(1.0_f32, LINE))
                .inner_margin(SPACE_8)
                .show(ui, |ui| {
                    egui::ScrollArea::vertical()
                        .max_height(360.0)
                        .show(ui, |ui| {
                            for record in run.steps.iter().filter(|record| record.started.is_some())
                            {
                                ui.label(
                                    RichText::new(format!(
                                        "{} {} — {}",
                                        record.id,
                                        record.title,
                                        record.outcome.label()
                                    ))
                                    .strong(),
                                );
                                for line in record.result_lines() {
                                    ui.label(line);
                                }
                            }
                        });
                });
        }
    }
}

/// Save a copy of the report where the person chooses (never overwrites).
#[cfg(test)]
fn save_dialog(
    report: &str,
    log: Option<&Active>,
    pick: impl FnOnce() -> Option<PathBuf>,
) -> String {
    let log = log.map(Active::child);
    if let Some(log) = &log {
        log.control(Control::SaveReport, Disposition::Accepted);
    }
    finish_report_save(report, log.as_ref(), pick())
}

fn finish_report_save(report: &str, log: Option<&Active>, path: Option<PathBuf>) -> String {
    let (message, disposition) = match path {
        Some(path) => match super::report::save_copy(report, &path) {
            Ok(()) => (format!("Saved {}.", path.display()), Disposition::Applied),
            Err(error) => (format!("Not saved: {error}"), Disposition::Failed),
        },
        None => ("Not saved.".into(), Disposition::Cancelled),
    };
    if let Some(log) = log {
        log.control(Control::SaveReport, disposition);
    }
    message
}

struct Launch {
    dir: PathBuf,
    legacy_dir: Option<PathBuf>,
    requested_mode: Option<Mode>,
    show_modes: bool,
    report: Option<PathBuf>,
    preview: Option<Plan>,
    selected: Option<Plan>,
    error: Option<String>,
    text: Option<String>,
}

impl Launch {
    fn open(&mut self, path: PathBuf, log: Option<&Active>, control: Control) {
        self.text = None;
        match resume::open(&path) {
            Ok(plan) if self.requested_mode.is_none_or(|mode| mode == plan.mode) => {
                self.preview = Some(plan);
                self.error = None;
            }
            result => {
                self.preview = None;
                self.error = Some(result.err().unwrap_or_else(|| {
                    "This report uses a different mode from the one selected at launch.".into()
                }));
            }
        }
        self.report = Some(path);
        if let Some(log) = log {
            let disposition = if self.preview.is_some() {
                Disposition::Applied
            } else {
                Disposition::Failed
            };
            log.control(control, disposition);
        }
    }

    fn picked(&mut self, path: Option<PathBuf>, log: Option<&Active>, control: Control) {
        if let Some(path) = path {
            self.open(path, log, control);
        } else if let Some(log) = log {
            log.control(control, Disposition::Cancelled);
        }
    }

    fn show(
        &mut self,
        ui: &mut egui::Ui,
        log: Option<&Active>,
        mut pick: impl FnMut(&Path, Option<Active>, Control) -> bool,
    ) -> Option<Mode> {
        ui.label(RichText::new("Welcome to Rig Check").size(TITLE).strong());
        let mut mode = None;
        ui.horizontal(|ui| {
            if button(ui, "Start new", true).clicked() {
                self.show_modes = true;
                mode = self.requested_mode;
                if let Some(log) = log {
                    log.control_value(Control::StartNew, Disposition::Accepted, mode, None, None);
                }
            }
            let locations = [
                Some(self.dir.as_path()),
                crate::output_paths::legacy_loose_reports(&self.dir),
                self.legacy_dir.as_deref(),
            ];
            let has_report = locations.into_iter().flatten().any(resume::has_reports);
            if button(ui, "Open last report", has_report).clicked() {
                let log = log.map(Active::child);
                if let Some(log) = &log {
                    log.control(Control::OpenLastReport, Disposition::Accepted);
                }
                let selected = resume::last_report_across(
                    locations.into_iter().flatten(),
                    self.requested_mode,
                );
                if let Some(path) = selected {
                    self.open(path, log.as_ref(), Control::OpenLastReport);
                } else if let Some(log) = &log {
                    log.control(Control::OpenLastReport, Disposition::Failed);
                }
            }
            if button(ui, "Choose report…", true).clicked() {
                let log = log.map(Active::child);
                if let Some(log) = &log {
                    log.control(Control::ChooseReport, Disposition::Accepted);
                }
                if !pick(&self.dir, log.clone(), Control::ChooseReport)
                    && let Some(log) = &log
                {
                    log.control(Control::ChooseReport, Disposition::Blocked);
                }
            }
        });
        let mut browse = None;
        for (folder, label) in [
            (
                crate::output_paths::legacy_loose_reports(&self.dir),
                "Browse earlier reports…",
            ),
            (
                self.legacy_dir.as_deref(),
                if cfg!(target_os = "macos") {
                    "Browse Application Support…"
                } else {
                    "Browse previous report location…"
                },
            ),
        ] {
            if let Some(dir) = folder.filter(|dir| dir.is_dir())
                && button(ui, label, true).clicked()
            {
                browse = Some(dir);
                break;
            }
        }
        if let Some(dir) = browse {
            let log = log.map(Active::child);
            if let Some(log) = &log {
                log.control(Control::BrowseLegacyReports, Disposition::Accepted);
            }
            if !pick(dir, log.clone(), Control::BrowseLegacyReports)
                && let Some(log) = &log
            {
                log.control(Control::BrowseLegacyReports, Disposition::Blocked);
            }
        }
        if let Some(path) = &self.report {
            ui.add_space(SPACE_16);
            ui.label(path.display().to_string());
            if let Some(error) = &self.error {
                ui.label(RichText::new(error).color(DANGER));
            }
            if let Some(plan) = &self.preview {
                let title = catalogue::step(plan.target)
                    .expect("validated resume step")
                    .title;
                ui.label(format!("{} · {}", plan.mode.label(), plan.rig));
                ui.label(RichText::new(format!("Continue at {} {title}", plan.target)).strong());
                for note in &plan.notes {
                    ui.label(note);
                }
                let reusable = plan.reused_steps();
                if !reusable.is_empty() {
                    ui.label(format!("Passed checks eligible for reuse: {reusable}"));
                }
                ui.label("Rig Check will verify firmware and read the current device settings before continuing.");
                if button(ui, "Resume…", true).clicked() {
                    if let Some(log) = log {
                        log.control_value(
                            Control::ResumeReport,
                            Disposition::Accepted,
                            Some(plan.mode),
                            None,
                            Some(plan.target),
                        );
                    }
                    self.selected = self.preview.take();
                    return self.selected.as_ref().map(|plan| plan.mode);
                }
            }
            if button(
                ui,
                if self.text.is_some() {
                    "Hide report"
                } else {
                    "Preview report"
                },
                true,
            )
            .clicked()
            {
                let visible = self.text.is_none();
                let mut disposition = Disposition::Applied;
                if visible {
                    let result = super::report::read_text(path);
                    if result.is_err() {
                        disposition = Disposition::Failed;
                    }
                    self.text = Some(result.unwrap_or_else(|error| error.to_string()));
                } else {
                    self.text = None;
                }
                if let Some(log) = log {
                    log.control_value(
                        Control::PreviewReport,
                        disposition,
                        None,
                        Some(visible),
                        None,
                    );
                }
            }
            if let Some(text) = &self.text {
                egui::ScrollArea::vertical()
                    .max_height(300.0)
                    .show(ui, |ui| {
                        // The full file may contain thousands of message lines.
                        ui.monospace(text.split("\nSTEPS\n").next().unwrap_or(text));
                    });
            }
        }
        mode
    }
}

type StartRun = Arc<dyn Fn(Mode, Option<Plan>, ChannelOperator) + Send + Sync>;

/// The eframe application.
pub struct App {
    wizard: Wizard,
    start: StartRun,
}

impl App {
    pub fn new(
        dir: PathBuf,
        legacy_dir: Option<PathBuf>,
        requested_mode: Option<Mode>,
        start: impl Fn(Mode, Option<Plan>, ChannelOperator) + Send + Sync + 'static,
    ) -> Self {
        Self {
            wizard: Wizard {
                launch: Some(Launch {
                    dir,
                    legacy_dir,
                    requested_mode,
                    show_modes: false,
                    report: None,
                    preview: None,
                    selected: None,
                    error: None,
                    text: None,
                }),
                local: Active::local_operation(),
                ..Wizard::default()
            },
            start: Arc::new(start),
        }
    }

    fn start_if_ready(&mut self, ctx: &egui::Context) {
        if let Some(mode) = self.wizard.mode
            && self.wizard.to_runner.is_none()
        {
            let start = self.start.clone();
            let plan = self
                .wizard
                .launch
                .as_mut()
                .and_then(|launch| launch.selected.take());
            spawn(&mut self.wizard, ctx, move |op| start(mode, plan, op));
        }
    }
}

impl Drop for App {
    fn drop(&mut self) {
        // Record on the UI thread before the window releases the reply
        // channel and the process starts shutting down its session log.
        self.wizard
            .diagnostic
            .lock()
            .unwrap()
            .close(self.wizard.local.as_ref());
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if !ctx.input(|input| input.viewport().close_requested()) {
            self.wizard.show(ctx);
            self.start_if_ready(ctx);
        }
    }
}

pub fn apply_theme(ctx: &egui::Context) {
    theme::apply(ctx);
}

/// The screens drawn for the owner's design review (#248).
pub fn mockup_states() -> Vec<(&'static str, Wizard)> {
    use super::catalogue::START_NOTICE;
    let practice = |prompt: Option<Prompt>| {
        let mut wizard = Wizard {
            mode: Some(Mode::Practice),
            prompt,
            ..Wizard::default()
        };
        wizard.focus_armed = false;
        wizard
    };
    let mut done = Vec::new();
    for (id, outcome) in [
        (StepId(0, 1), Outcome::Passed),
        (StepId(0, 2), Outcome::Passed),
        (StepId(0, 3), Outcome::Passed),
        (StepId(1, 1), Outcome::Passed),
        (StepId(1, 2), Outcome::Passed),
        (StepId(2, 1), Outcome::Passed),
        (StepId(2, 2), Outcome::Passed),
        (StepId(3, 1), Outcome::Passed),
        (StepId(3, 2), Outcome::SkippedByPerson),
        (StepId(3, 3), Outcome::Passed),
    ] {
        let mut record = StepRecord::new(id);
        record.outcome = outcome;
        done.push(record);
    }
    let with_progress = |mut wizard: Wizard, upto: usize| {
        wizard.progress = done[..upto].to_vec();
        wizard.start_accepted = Some(catalogue::START_NOTICE);
        wizard
    };
    let mut states = vec![
        (
            "01-choose-mode",
            Wizard {
                focus_armed: false,
                ..Wizard::default()
            },
        ),
        ("02-start-notice", practice(Some(Prompt::Start(START_NOTICE.into())))),
        (
            "03-step-card-read",
            with_progress(practice(Some(Prompt::Card(StepId(1, 1), Mode::Practice, None))), 3),
        ),
        (
            "04-step-card-live",
            with_progress(practice(Some(Prompt::Card(StepId(4, 3), Mode::Real, None))), 10),
        ),
        ("05-running", {
            let mut w = with_progress(practice(None), 9);
            w.running = Some(StepId(3, 3));
            let now = Instant::now();
            w.step_start = Some(now);
            w.activity = Some((Progress::counted("Current program: reading words 384–415", 12, 35, "reads"), now));
            w
        }),
        ("06-listening", {
            let mut w = with_progress(practice(None), 10);
            w.running = Some(StepId(7, 1));
            let now = Instant::now();
            w.step_start = Some(now);
            w.activity = Some((Progress::watching("Watching for the selector"), now));
            w.guided_action = Some((Arc::new(AtomicBool::new(false)), Arc::new(super::guided::ActionClock::default())));
            w.instruction = Some((
                StepId(7, 1),
                "Turn the selector to Spank 2.".into(),
                "Spank 2.".into(),
            ));
            w
        }),
        (
            "07-not-seen",
            with_progress(
                practice(Some(Prompt::NotSeen {
                    step: StepId(7, 1),
                    what: "Expected a program change to Spank 2. Saw no matching change.".into(),
                })),
                10,
            ),
        ),
        (
            "08-listening-question",
            with_progress(
                practice(Some(Prompt::Ask(Question {
                    step: StepId(4, 3),
                    text: "Now play the test model (B) and compare it with the sound you just played (A). Is the lowest string tuned lower (drop D)?".into(),
                    verified_by_bytes: vec![
                        "the test model is in the working buffer: all 1,092 words read back".into(),
                        "subtle settings (one pickup, tone capacitor, pot values) are proven by this byte check, not by ear".into(),
                    ],
                }))),
                10,
            ),
        ),
    ];
    let notice = SaveNotice {
        device: "Variax",
        effect: catalogue::SaveEffect::OwnBytes,
        slot: "Spank 1 (flash slot 14)".into(),
        backup_step: StepId(3, 4),
        backup_file: "variax-library/14-Spank-1.bin".into(),
        backup_sha256: "4e6b812d0c9a5e7f13b2d6a8c0f1e2d3b4a5968778695a4b3c2d1e0f9a8b33d5".into(),
        confirmation: "STORE VARIAX Spank 1".into(),
    };
    let mut save = practice_mockup_at(
        StepId(5, 1),
        Prompt::Save {
            text: notice.text(),
            confirmation: notice.confirmation,
        },
    );
    save.running = Some(StepId(5, 1));
    states.push(("09-save-notice", save));
    let mut record = StepRecord::new(StepId(2, 3));
    record.started = Some("2026-11-25 22:02:00 UTC".into());
    record.attempt = Some(1);
    record.outcome = Outcome::Passed;
    record.show("Channel 1A: Practice 1A");
    record.look_at(
        "If the PODxt Live is already on this channel, does its display show the same name?",
        "Practice 1A",
    );
    let mut difference = with_progress(
        practice(Some(Prompt::Finished(Box::new(record.clone())))),
        10,
    );
    difference.different_open = true;
    difference.typed = "Other tone".into();
    let mut run = RunRecord::new(Mode::Practice, "2026-11-25 22:00:00 UTC".into());
    for record in &done {
        *run.step_mut(record.id) = record.clone();
    }
    *run.step_mut(record.id) = record.clone();
    run.rig_state = "The PODxt Live tone is the starting tone (all 168 bytes). The Variax plays the starting program (1,092 words). Guitar interface released. Interface 1 driver: snd-usb-variax (expected).".into();
    run.finished = true;
    let report = super::report::render_plain(&run, "2026-11-25 22:05:00 UTC");
    let mut summary = with_progress(
        practice(Some(Prompt::Done {
            run: Box::new(run),
            report,
            path: "rig-check-output/rig-check-20261125T220000Z.txt".into(),
        })),
        10,
    );
    summary.preview = true;
    states.push(("10-summary-preview", summary));
    let mut result = with_progress(
        practice(Some(Prompt::Finished(Box::new(record.clone())))),
        10,
    );
    result.progress.push(record);
    result.focus_armed = true;
    states.push(("11-step-result", result));
    let mut history = with_progress(
        practice(Some(Prompt::Card(StepId(2, 2), Mode::Practice, None))),
        6,
    );
    history
        .progress
        .last_mut()
        .unwrap()
        .show("PODxt Live, firmware 3.01 (verified device)");
    history.go_back();
    states.push(("12-review-result", history));
    let mut start = practice(Some(Prompt::Card(StepId(0, 1), Mode::Practice, None)));
    start.start_accepted = Some(catalogue::START_NOTICE);
    start.go_back();
    states.push(("13-review-start", start));
    states.push(("14-display-difference", difference));
    states.extend(skip_recovery_mockups());
    states
}

fn skip_recovery_mockups() -> [(&'static str, Wizard); 5] {
    let skipped = StepId(2, 3);
    let current = StepId(2, 5);
    let make = || {
        let mut wizard = practice_mockup_at(current, Prompt::Card(current, Mode::Practice, None));
        let record = wizard
            .progress
            .iter_mut()
            .find(|rec| rec.id == skipped)
            .unwrap();
        record.outcome = Outcome::SkippedByPerson;
        wizard.recovery_offers = vec![RecoveryOffer {
            id: skipped,
            refusal: None,
        }];
        wizard.reviewing = Some(Review::Result(skipped));
        wizard
    };
    let review = make();
    let mut confirm = make();
    confirm.recovery_screen = Some(RecoveryScreen::Confirm(skipped));
    let mut unavailable = make();
    unavailable.recovery_offers[0].refusal =
        Some("Step 2.1 must identify a verified PODxt Live for recovery.".into());
    let mut returned = make();
    returned.reviewing = None;
    returned.recovery_offers.clear();
    let mut recovered = StepRecord::new(skipped);
    recovered.recovered_skip = true;
    recovered.started = Some("2026-11-28 22:05:00 UTC".into());
    recovered.attempt = Some(1);
    recovered.outcome = Outcome::Passed;
    recovered.show("You skipped this check earlier. This attempt ran from history.");
    recovered.show("Channel 1A: Practice 1A");
    recovered.look_at(
        "If the PODxt Live is already on this channel, does its display show the same name?",
        "Practice 1A",
    );
    history::record(&mut returned.progress, recovered.clone());
    let mut result = make();
    result.reviewing = None;
    result.recovery_offers.clear();
    result.prompt = Some(Prompt::Finished(Box::new(recovered.clone())));
    history::record(&mut result.progress, recovered);
    [
        ("15-review-skipped", review),
        ("16-confirm-skipped", confirm),
        ("17-skipped-unavailable", unavailable),
        ("18-return-after-skipped", returned),
        ("19-recovered-result", result),
    ]
}

fn practice_mockup_at(id: StepId, prompt: Prompt) -> Wizard {
    let progress = catalogue::RUN_ORDER
        .iter()
        .copied()
        .take_while(|&candidate| candidate != id)
        .filter(|&candidate| {
            catalogue::step(candidate)
                .unwrap()
                .not_in_this_version
                .is_none()
        })
        .map(|candidate| {
            let mut record = StepRecord::new(candidate);
            record.outcome = match candidate {
                catalogue::PODXT_COMPATIBILITY => {
                    Outcome::verified_firmware_skip("PODxt Live", "3.01")
                }
                catalogue::VARIAX_EVIDENCE => Outcome::verified_firmware_skip("Variax", "3.10"),
                _ => Outcome::Passed,
            };
            record
        })
        .collect();
    Wizard {
        mode: Some(Mode::Practice),
        prompt: Some(prompt),
        start_accepted: Some(catalogue::START_NOTICE),
        progress,
        ..Wizard::default()
    }
}

const LAPTOP_MOCKUP_SIZE: (u32, u32) = (1120, 760);
const LAPTOP_MOCKUP_SCALES: [(&str, u32); 2] = [("laptop", 1), ("retina", 2)];

fn practice_result_mockup(id: StepId, observations: &[&str]) -> Wizard {
    let mut record = StepRecord::new(id);
    record.outcome = Outcome::Passed;
    record.started = Some("2026-11-25 22:02:00 UTC".into());
    record.attempt = Some(1);
    for &line in observations {
        record.show(line);
    }
    let mut wizard = practice_mockup_at(id, Prompt::Finished(Box::new(record.clone())));
    wizard.progress.push(record);
    wizard
}

fn laptop_mockup_states() -> [(&'static str, Wizard); 10] {
    let vdi = StepId(6, 1);
    let usb = StepId(0, 2);
    let guitar_interface = StepId(1, 2);
    let rig_guard = catalogue::RIG_GUARD;
    let card = |id| practice_mockup_at(id, Prompt::Card(id, Mode::Practice, None));
    let mut ready = practice_mockup_at(
        vdi,
        Prompt::PrepareAction {
            step: vdi,
            see: "Wait for the countdown before unplugging the VDI cable from the guitar.".into(),
            hear: "After unplugging, the guitar goes silent.".into(),
        },
    );
    ready.running = Some(vdi);
    [
        ("vdi-card", card(vdi)),
        ("vdi-get-ready", ready),
        ("expression-pedal", card(StepId(7, 4))),
        ("podxt-channel-recall", card(StepId(4, 7))),
        ("usb-inventory-card", card(usb)),
        (
            "usb-inventory-result",
            practice_result_mockup(
                usb,
                &[
                    "USB devices: 2",
                    "Port 1-1: Practice hub",
                    "Port 1-2: PODxt Live",
                ],
            ),
        ),
        ("guitar-interface-card", card(guitar_interface)),
        (
            "guitar-interface-result",
            practice_result_mockup(
                guitar_interface,
                &[
                    "Guitar interface opened (interface 1 claimed). No message was sent.",
                    "Guitar interface released.",
                    "Interface 1 driver: snd-usb-variax (expected).",
                    "After: interface 1 driver snd-usb-variax.",
                    "Guitar interface opened and given back.",
                ],
            ),
        ),
        ("rig-guard-card", card(rig_guard)),
        (
            "rig-guard-result",
            practice_result_mockup(
                rig_guard,
                &[
                    "Rig: the PODxt Live tone is the starting tone (all 168 bytes).",
                    "Rig: the Variax plays the starting program (1,092 words).",
                    "Rig: Guitar interface released.",
                    "Rig: Interface 1 driver: snd-usb-variax (expected).",
                ],
            ),
        ),
    ]
}

// Use the synthetic 2.2 recheck mismatch covered by the continuation tests.
fn blocked_resume_mockups() -> [(&'static str, Wizard); 2] {
    let reason = concat!(
        "The PODxt Live channel or tone differs from the saved starting state. Use the original ",
        "report to return the channel and current tone settings by hand, then reopen it. ",
        "Leave the bank unchanged."
    );
    let blocked = BlockedResume {
        target: StepId(3, 3),
        check: StepId(2, 2),
        reason: reason.into(),
        details: vec![
            "PODxt Live channel · expected 5B · observed 5B".into(),
            "byte 159 (linked Variax model (CC 120)) · expected 0x14 · actual 0x15 · XOR 0x01 · 1 bit(s)"
                .into(),
        ],
    };
    let error = "PODxt Live interface 0 release failed: simulated USB release error";
    [
        (
            "resume-blocked",
            ResumeCleanup::Released,
            "PODxt Live interface 0 released.".to_owned(),
        ),
        (
            "resume-cleanup-failed",
            ResumeCleanup::Failed(error.into()),
            format!("USB cleanup failed: {error}"),
        ),
    ]
    .map(|(name, cleanup, status)| {
        let mut run = RunRecord::new(Mode::Practice, "2026-11-25 22:00:00 UTC".into());
        run.finished = true;
        run.continued_from = Some("demo/rig-check-source.txt".into());
        run.continuation_pending = true;
        run.resume_cleanup = Some(cleanup);
        run.blocked_resume = Some(blocked.clone());
        run.rig_state = format!("{reason} {status}");
        let report = super::report::render_plain(&run, "2026-11-25 22:02:00 UTC");
        let wizard = Wizard {
            mode: Some(Mode::Practice),
            prompt: Some(Prompt::Done {
                run: Box::new(run),
                report,
                path: "demo/rig-check-attempt.txt".into(),
            }),
            ..Wizard::default()
        };
        (name, wizard)
    })
}

/// Render every mockup screen into `dir` as PNG (new files only).
pub fn write_mockups(dir: &std::path::Path) -> Result<Vec<std::path::PathBuf>, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut written = Vec::new();
    let mut save = |name: &str, image: image::RgbaImage| -> Result<(), String> {
        let mut png = Vec::new();
        image
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .map_err(|e| e.to_string())?;
        let path = dir.join(format!("{name}.png"));
        crate::shared::document::save_new(&path, &png)?;
        written.push(path);
        Ok(())
    };
    for (name, mut wizard) in mockup_states() {
        // Draw both running states at the start of their demo clocks.
        if let Some(start) = &mut wizard.step_start {
            *start = Instant::now();
        }
        if let Some((_, clock)) = &mut wizard.guided_action {
            *clock = Arc::new(super::guided::ActionClock::default());
        }
        save(name, raster::render(1180, 800, |ctx| wizard.show(ctx)))?;
    }
    let (width, height) = LAPTOP_MOCKUP_SIZE;
    for (prefix, scale) in LAPTOP_MOCKUP_SCALES {
        for (name, mut wizard) in laptop_mockup_states()
            .into_iter()
            .chain(blocked_resume_mockups())
        {
            save(
                &format!("{prefix}-{name}"),
                raster::render_scaled(width, height, scale, |ctx| wizard.show(ctx)),
            )?;
        }
    }
    Ok(written)
}

#[cfg(test)]
mod tests;
