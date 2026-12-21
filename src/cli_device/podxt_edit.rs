use super::{CommandError, Report};
use crate::outputln;
use crate::session_log::{Disposition, Endpoint, Operation};
use line6_devices::family::podxt::{Control, LiveControl, LiveTarget, Setting, Target, Value};
use std::ffi::OsString;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Request {
    Stage(LiveTarget),
    Send(LiveTarget),
    Cancel,
}

impl Request {
    pub(super) fn parse(
        args: &[OsString],
        stage: bool,
        usage: impl Fn() -> String,
    ) -> Result<(Self, &[OsString]), String> {
        if let [cancel, rest @ ..] = args
            && cancel == "--cancel"
            && matches!(rest, [] | [_])
            && rest.iter().all(|arg| arg == "--json")
        {
            return Ok((Self::Cancel, rest));
        }
        let [family, key, value, rest @ ..] = args else {
            return Err(usage());
        };
        if family != "podxt" {
            return Err(usage());
        }
        let key = key.to_str().ok_or_else(&usage)?;
        let value = value.to_str().ok_or_else(&usage)?;
        let target = parse_target(key, value)?;
        Ok((
            if stage {
                Self::Stage(target)
            } else {
                Self::Send(target)
            },
            rest,
        ))
    }
}

pub(super) fn parse_target(key: &str, value: &str) -> Result<LiveTarget, String> {
    Ok(if let Some(control) = Control::from_name(key) {
        let value = match value {
            "on" if control.is_switch() && !control.is_routing() => Target::On,
            "off" if control.is_switch() && !control.is_routing() => Target::Off,
            "post" if control.is_routing() => Target::On,
            "pre" if control.is_routing() => Target::Off,
            _ if control.is_switch() => {
                return Err(format!(
                    "{key}: use {}.",
                    if control.is_routing() {
                        "pre or post"
                    } else {
                        "on or off"
                    }
                ));
            }
            _ => Target::Value(
                value
                    .parse()
                    .ok()
                    .and_then(Value::new)
                    .ok_or_else(|| format!("{key}: use a whole number from 0 to 127."))?,
            ),
        };
        LiveTarget::Basic(control, value)
    } else if let Some(setting) = Setting::from_name(key) {
        LiveTarget::Additional(setting, setting.parse(value)?)
    } else {
        return Err(format!(
            "Unknown PODxt Live control {key:?}. Run 'device edit --help' for the control list."
        ));
    })
}

pub fn print_podxt_edit_help() -> Result<(), CommandError> {
    let names = Control::ALL
        .into_iter()
        .map(Control::name)
        .chain(Setting::ALL.into_iter().map(Setting::name))
        .collect::<Vec<_>>();
    for line in names.chunks(7) {
        outputln!("  {}", line.join(", "))?;
    }
    outputln!(
        "\nKnobs take 0–127, switches take on/off, and routing takes pre/post.
Gate threshold uses dB (-96 to 0), tempo uses BPM (30–240), and mod speed and delay time use raw 14-bit values.
Models use zero-based indices or hexadecimal IDs. Mic uses 0–3, NOTE and tweak use 0–13, and pedal assignment uses 0–2.
Stage previews without sending an edit. Edit changes the playing buffer only. Both require --yes and --confirm.
Use device edit-session podxt to apply several staged controls together.
Press Ctrl+C to request cancellation and checked release."
    )?;
    Ok(())
}

#[derive(Debug, serde::Serialize)]
pub(super) struct ResultRow {
    pub(super) control: &'static str,
    pub(super) channel: String,
    pub(super) before: u16,
    pub(super) requested: u16,
    pub(super) observed: Option<u16>,
    pub(super) unsaved: bool,
}

impl ResultRow {
    pub(super) fn summary(&self) -> String {
        match self.observed {
            None => format!(
                "{} on {}: {} → {} (preview only).",
                self.control, self.channel, self.before, self.requested
            ),
            Some(observed) => format!(
                "{} on {}: {} → {} (verified read-back {}). {}",
                self.control,
                self.channel,
                self.before,
                self.requested,
                observed,
                if self.unsaved {
                    "Unsaved working-buffer edit. No preset was stored."
                } else {
                    "No new draft was detected."
                },
            ),
        }
    }
}

const EDIT_CONSENT: &str =
    "PODxt Live access declined. Specify both --yes and --confirm, or use --cancel.";

#[cfg(not(all(
    not(test),
    feature = "usb",
    any(target_os = "linux", target_os = "macos", target_os = "windows")
)))]
pub(super) fn unsupported(request: &super::Request, edit: Request, trace: &Operation) -> Report {
    run_with(request, edit, trace, |_, _, _| {
        Report::failed(CommandError::refused(
            "PODxt Live edits and previews require a supported USB build.",
        ))
    })
}

pub(super) fn run_with(
    request: &super::Request,
    edit: Request,
    trace: &Operation,
    execute: impl FnOnce(LiveTarget, bool, &Operation) -> Report,
) -> Report {
    let trace = trace.child(Endpoint::Podxt);
    let (target, staged) = match edit {
        Request::Stage(target) => (target, true),
        Request::Send(target) => (target, false),
        Request::Cancel => {
            trace.podxt_action(
                crate::session_log::PodxtAction::DiscardStagedEdits,
                Disposition::Cancelled,
            );
            trace.finished(false);
            return Report::failed(CommandError::cancelled(
                "PODxt Live edit command cancelled. No device was opened.",
            ));
        }
    };
    let control = target.control();
    let intent = intent(staged, control);
    let disposition = if request.yes && request.confirm {
        Disposition::Accepted
    } else {
        Disposition::Blocked
    };
    trace.podxt_control(control, intent(None, None), disposition);
    let report = if disposition == Disposition::Accepted {
        execute(target, staged, &trace)
    } else {
        Report::failed(CommandError::refused(EDIT_CONSENT))
    };
    trace.finished(report.error.is_none());
    report
}

pub(super) fn intent(
    staged: bool,
    control: LiveControl,
) -> impl Fn(Option<u16>, Option<u16>) -> crate::session_log::UiAction {
    use crate::session_log::{PodxtEditScope, PodxtEditValue, PodxtGesture, PodxtInput, UiAction};

    move |old, new| {
        let (Some(old), Some(new)) = (old, new) else {
            return UiAction::Button;
        };
        let action = match control {
            LiveControl::Basic(control) if control.is_switch() => UiAction::Switch {
                old: control.is_on(old as u8),
                new: control.is_on(new as u8),
            },
            LiveControl::Additional(setting)
                if setting.model_list().is_some()
                    || matches!(
                        setting,
                        Setting::Mic
                            | Setting::ModNote
                            | Setting::DelayNote
                            | Setting::TweakParam
                            | Setting::PedalAssign
                    ) =>
            {
                UiAction::Choice { old, new }
            }
            _ => UiAction::Dial {
                old: old.into(),
                new: new.into(),
            },
        };
        if staged {
            let input = PodxtInput::Other;
            UiAction::PodxtEdit {
                scope: PodxtEditScope::Staged,
                gesture: match action {
                    UiAction::Switch { .. } => PodxtGesture::Switch(input),
                    UiAction::Choice { .. } => PodxtGesture::Choice(input),
                    _ => PodxtGesture::Dial(input),
                },
                old: Some(PodxtEditValue::Controller(old)),
                new: PodxtEditValue::Controller(new),
            }
        } else {
            action
        }
    }
}
