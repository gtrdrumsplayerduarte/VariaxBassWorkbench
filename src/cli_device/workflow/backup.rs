use super::*;
use crate::{
    library_backup::{self, CaptureChecks, Which},
    podxt_library::CompletedPodxtBackup,
    variax_library::{BackupSource, CompletedVariaxBackup},
};
use line6_devices::{backup as files, family::podxt, session::Log};
use std::{
    cell::{Cell, RefCell},
    path::Path,
};

pub(in crate::cli_device) fn offered(family: Option<DeviceFamily>, full: bool) -> bool {
    if full {
        library_backup::full_variax_offered()
    } else {
        library_backup::offered_for(which(family))
    }
}

fn which(family: Option<DeviceFamily>) -> Which {
    if family == Some(DeviceFamily::PodXt) {
        Which::Podxt
    } else {
        Which::Variax
    }
}

pub(super) fn run<B: Backend>(
    backend: &B,
    lease: &B::Lease,
    location: &Location,
    profile: ProductProfile,
    trace: &Trace,
    request: &Request,
    row: &mut UnitReport,
) -> Result<(), Failure> {
    let default;
    let root = match request.output.as_deref() {
        Some(root) => root,
        None => {
            default = crate::output_paths::backup().ok_or_else(|| {
                Failure::refused("Default backup folder unavailable. Provide --output DIRECTORY.")
            })?;
            &default
        }
    };
    let full = request.action == Action::FullBackup;
    let which = which(Some(profile.family()));
    let stopping = || backend.stopping();
    let refused = RefCell::new(None);
    let cleanup_failed = Cell::new(false);
    let family = match which {
        Which::Podxt => Family::Podxt,
        Which::Variax => Family::Variax,
    };
    let identity = |identity: &Identity| {
        check_identity(identity, family, &stopping, &mut refused.borrow_mut())
    };
    let checks = CaptureChecks {
        stopping: &stopping,
        identity: &identity,
        cleanup_failed: &cleanup_failed,
    };
    let mut folder = if full {
        library_backup::begin_full_variax_capture(root)
    } else {
        library_backup::begin_capture(which, root)
    }
    .map_err(Failure::refused)?;
    let mut captured = None;
    let progress = |line: &str| backend.backup_progress(line);
    progress(match which {
        Which::Variax => "Starting the Variax backup. The guitar will change preset.",
        Which::Podxt => "Starting the PODxt Live backup. The current tone stays put.",
    });
    let mut read = |folder: &mut files::BackupFolder| {
        backend.with_link(lease, location, profile, trace, |link| {
            let result = match which {
                Which::Variax if full => {
                    library_backup::read_full_variax_on(link, folder, stopping, progress)
                        .map(|library| Capture::FullVariax(Box::new(library)))
                }
                Which::Variax => library_backup::read_variax_on(link, folder, &checks, progress)
                    .map(|library| Capture::Variax(Box::new(library))),
                Which::Podxt => library_backup::read_podxt_library(link, folder, &checks, progress)
                    .map(|(library, packs)| Capture::Podxt(library, packs)),
            };
            match result {
                Ok(capture) => {
                    captured = Some(capture);
                    Ok(())
                }
                Err(detail) => Err(if cleanup_failed.get() {
                    Failure {
                        state: State::CleanupFailed,
                        detail,
                    }
                } else if stopping() {
                    Failure {
                        state: State::Cancelled,
                        detail,
                    }
                } else {
                    refused
                        .borrow_mut()
                        .take()
                        .unwrap_or_else(|| incomplete(detail))
                }),
            }
        })
    };
    let mut outcome = read(&mut folder);
    if which == Which::Variax
        && !full
        && !stopping()
        && let Err(error) = &outcome
        && error.state == State::Incomplete
        && library_backup::identity_miss(&error.detail)
    {
        library_backup::retry_variax_connection(&mut folder, &error.detail);
        progress("The guitar did not answer. Trying the backup once more.");
        backend.before_variax_reopen();
        outcome = if stopping() {
            Err(Failure::cancelled())
        } else {
            read(&mut folder)
        };
    }
    let mut count = 0;
    let mut summary = String::new();
    if let Some(capture) = &captured {
        count = capture.count();
        summary = capture.summary();
        let saved = capture.save(&mut folder);
        if outcome.is_ok() {
            outcome = if capture.cleanup_failed() {
                Err(Failure {
                    state: State::CleanupFailed,
                    detail: "Device session cleanup failed.".into(),
                })
            } else if stopping() {
                Err(Failure::cancelled())
            } else if let Err(error) = saved {
                Err(incomplete(format!("Saving the backup failed: {error}")))
            } else if !capture.complete() {
                Err(incomplete(
                    "The library sweep stopped before all entries were captured.",
                ))
            } else {
                Ok(())
            };
        } else if let (Err(failure), Err(error)) = (&mut outcome, saved) {
            failure
                .detail
                .push_str(&format!(" Saving the backup failed: {error}"));
        }
        publish_read_identity(row, capture.evidence()?, None)?;
    }
    let complete = outcome.is_ok();
    if let Err(error) = &outcome {
        folder.line(format!("PARTIAL BACKUP: {}", error.detail));
    }
    let path = folder.finish(complete).map_err(|error| {
        let detail = format!("Partial backup. {error}");
        outcome.as_ref().err().map_or_else(
            || incomplete(detail.clone()),
            |original| Failure {
                state: original.state,
                detail: format!("{} {detail}", original.detail),
            },
        )
    })?;
    row.backup = Some(BackupReport {
        path: path.clone(),
        complete: false,
        captured_entries: count,
    });
    if let Err(mut error) = outcome {
        error.detail = format!("Partial backup. {} {summary}", error.detail)
            .trim_end()
            .to_owned();
        return Err(error);
    }
    let preference_error = captured
        .expect("a completed backup has a capture")
        .verify_and_remember(&path, location, backend.backup_preferences().as_ref())
        .map_err(incomplete)?;
    if let Some(error) = preference_error {
        summary.push_str(&format!(
            " Could not remember this library for startup: {error}"
        ));
    }
    row.backup.as_mut().unwrap().complete = true;
    row.detail = Some(summary);
    Ok(())
}

enum Capture {
    Variax(Box<variax::Library>),
    FullVariax(Box<variax::backup::FullLibrary>),
    Podxt(podxt::Library, String),
}

impl Capture {
    fn count(&self) -> usize {
        match self {
            Self::Variax(library) => library.presets.len(),
            Self::FullVariax(library) => library.programs_read(),
            Self::Podxt(library, _) => library.entries.len(),
        }
    }

    fn cleanup_failed(&self) -> bool {
        match self {
            Self::Variax(library) => library.release_error.is_some(),
            Self::FullVariax(library) => library.settings.release_error.is_some(),
            Self::Podxt(_, _) => false,
        }
    }

    fn complete(&self) -> bool {
        match self {
            Self::Variax(library) => library.stopped.is_none(),
            Self::FullVariax(library) => library.complete(),
            Self::Podxt(library, _) => library.stopped.is_none(),
        }
    }

    fn summary(&self) -> String {
        match self {
            Self::Variax(library) => library_backup::variax_summary(library),
            Self::FullVariax(library) => library_backup::full_variax_summary(library),
            Self::Podxt(library, packs) => library_backup::podxt_summary(library, packs),
        }
    }

    fn save(&self, folder: &mut files::BackupFolder) -> Result<(), String> {
        match self {
            Self::Variax(library) => files::save_variax_library(folder, library),
            Self::FullVariax(library) => library.save(folder),
            Self::Podxt(library, _) => files::save_podxt_library(folder, library),
        }
    }

    fn evidence(&self) -> Result<Evidence, Failure> {
        match self {
            Self::Variax(library) => Ok(Evidence::from_identity(
                &library.identified.identity,
                Family::Variax,
            )),
            Self::FullVariax(library) => Ok(Evidence::from_identity(
                &library.settings.identified.identity,
                Family::Variax,
            )),
            Self::Podxt(library, _) => Identity::parse(&library.identity_reply)
                .map(|identity| Evidence::from_identity(&identity, Family::Podxt))
                .ok_or_else(|| incomplete("The PODxt backup has no complete identity.")),
        }
    }

    fn verify_and_remember(
        &self,
        path: &Path,
        location: &Location,
        preferences: Option<&crate::variax_library::LibraryPreferences>,
    ) -> Result<Option<String>, String> {
        let now = std::time::SystemTime::now();
        let remember_variax = |library: &variax::Library, source| {
            let receipt = CompletedVariaxBackup::verify(
                path.to_owned(),
                source,
                now,
                library_backup::backup_identity(library, location.path.clone()),
            )?;
            Ok(preferences.and_then(|prefs| prefs.remember_backup(&receipt).err()))
        };
        match self {
            Self::Variax(library) => remember_variax(library, BackupSource::DeviceCheck),
            Self::FullVariax(library) => {
                remember_variax(&library.settings, BackupSource::FullBackup)
            }
            Self::Podxt(_, _) => {
                let receipt = CompletedPodxtBackup::verify(
                    path.to_owned(),
                    now,
                    location.path.clone().into(),
                )?;
                Ok(preferences.and_then(|prefs| prefs.remember_podxt_backup(&receipt).err()))
            }
        }
    }
}
