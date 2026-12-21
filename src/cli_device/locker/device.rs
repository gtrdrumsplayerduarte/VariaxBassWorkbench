use super::*;
use crate::{
    cli_device::{
        Bridge, State,
        workflow::{Backend, Failure, locker as workflow},
    },
    hardware_gates::{Gate, run_if_unlocked, run_podxt_store},
};
use line6_devices::family::podxt::{EditorSyncCurrent, StoredTone};

#[cfg(all(
    not(test),
    feature = "usb",
    any(target_os = "linux", target_os = "macos", target_os = "windows")
))]
use crate::cli_device::{native::Native, system_inventory};

impl Locker {
    #[cfg(all(
        not(test),
        feature = "usb",
        any(target_os = "linux", target_os = "macos", target_os = "windows")
    ))]
    pub(super) fn read_native(
        &mut self,
        command: ReadSlots<'_>,
        trace: &Operation,
        terminal: DownloadTerminal<'_, '_>,
    ) -> Result<String, String> {
        self.read_attached(
            command,
            trace,
            system_inventory,
            &Native,
            crate::session_log::default_data_root().as_deref(),
            terminal,
        )
    }

    #[cfg(all(
        feature = "usb",
        any(target_os = "linux", target_os = "macos", target_os = "windows")
    ))]
    pub(in crate::cli_device) fn read_attached<B: Backend>(
        &mut self,
        command: ReadSlots<'_>,
        trace: &Operation,
        inventory: impl FnOnce() -> Result<Vec<Bridge>, String>,
        backend: &B,
        root: Option<&Path>,
        terminal: DownloadTerminal<'_, '_>,
    ) -> Result<String, String> {
        let ReadRequest {
            slots,
            revert,
            unit,
            startup,
        } = self.read_request(command)?;
        let mut observed = Vec::new();
        let summary = self.read_slots_with(
            &slots,
            revert,
            unit.as_deref(),
            trace,
            || {
                let bridges = inventory()?;
                observed.clone_from(&bridges);
                Ok(bridges)
            },
            backend,
        )?;

        // The binding is installed before opening, so it only proves this read
        // after read_slots_with has published the result and dropped its lease.
        // The CLI backup also requires the Device Check identity and read gates.
        if let Some(root) = root
            && !crate::hardware_gates::is_locked(Gate::IdentityRequest)
            && !crate::hardware_gates::is_locked(Gate::DeviceCheckCurrentSettingsRead)
            && !backend.stopping()
            && let Some((id, location)) = self.attachment.as_ref()
            && let Some(bridge) = observed.iter().find(|bridge| {
                id.strip_prefix("podxt:") == Some(bridge.id.as_str())
                    && bridge.location.as_ref() == Some(location)
            })
        {
            let mut input = terminal.input;
            let report = startup_backup::after_verified(
                crate::rig::DeviceFamily::PodXt,
                bridge,
                root,
                trace,
                startup.as_ref(),
                backend,
                |unit| {
                    startup_backup::prompt(unit, input.take(), terminal.errors, || {
                        backend.stopping()
                    })
                },
            );
            report
                .and_then(|report| startup_backup::write_alternate(report, terminal.errors))
                .map_err(|error| format!("{} Startup backup: {error}", summary.trim_end()))?;
        }
        Ok(summary)
    }

    #[cfg(all(
        not(test),
        feature = "usb",
        any(target_os = "linux", target_os = "macos", target_os = "windows")
    ))]
    pub(super) fn store_native(
        &mut self,
        slot: Option<Slot>,
        current: Option<Slot>,
        unit: Option<&str>,
        trace: &Operation,
    ) -> Result<String, String> {
        self.store_with(slot, current, unit, trace, system_inventory, &Native)
    }

    #[cfg(test)]
    pub(in crate::cli_device) fn read_with<B: Backend>(
        &mut self,
        slots: &[Slot],
        unit: Option<&str>,
        trace: &Operation,
        inventory: impl FnOnce() -> Result<Vec<Bridge>, String>,
        backend: &B,
    ) -> Result<String, String> {
        self.read_slots_with(slots, None, unit, trace, inventory, backend)
    }

    pub(in crate::cli_device) fn read_slots_with<B: Backend>(
        &mut self,
        slots: &[Slot],
        revert: Option<PodxtAction>,
        unit: Option<&str>,
        trace: &Operation,
        inventory: impl FnOnce() -> Result<Vec<Bridge>, String>,
        backend: &B,
    ) -> Result<String, String> {
        self.idle()?;
        let action = revert.unwrap_or(PodxtAction::ReadLibrary);
        trace.podxt_command(action, INPUT, Disposition::Accepted);
        let replaces_staging = revert.is_some() || slots.len() == Slot::all(&BankKind::ALL).count();
        let result = self
            .capture_slots(slots, unit, trace, inventory, backend)
            .and_then(|(tones, result)| {
                let count = tones.len();
                if revert.is_some() || result.is_ok() {
                    for tone in tones {
                        if replaces_staging {
                            self.staging.accept_read(tone.location);
                        } else {
                            self.staging.forget_retained(tone.location);
                        }
                        self.library.insert(tone.location.address(), tone.tone);
                    }
                }
                result.map_err(|failure| self.device_failure(failure))?;
                Ok(format!("Read {count} device slots.\n"))
            });
        trace.podxt_command(action, INPUT, outcome(&result));
        result
    }

    fn capture_slots<B: Backend>(
        &mut self,
        slots: &[Slot],
        unit: Option<&str>,
        trace: &Operation,
        inventory: impl FnOnce() -> Result<Vec<Bridge>, String>,
        backend: &B,
    ) -> Result<(Vec<StoredTone>, Result<(), Failure>), String> {
        if self.stopped {
            return Err(STOPPED.into());
        }
        run_if_unlocked(Gate::FullBackupRead, || {
            run_if_unlocked(Gate::CurrentSettingsRead, || {
                workflow::with_locker_unit(
                    &mut self.attachment,
                    unit,
                    trace,
                    inventory,
                    backend,
                    |link| Ok(workflow::read_on(link, slots, || backend.stopping(), trace)),
                )
                .map_err(|failure| self.device_failure(failure))
            })
        })
    }

    #[cfg(all(
        not(test),
        feature = "usb",
        any(target_os = "linux", target_os = "macos", target_os = "windows")
    ))]
    pub(super) fn revert_native(
        &mut self,
        slots: &[Slot],
        action: PodxtAction,
        unit: Option<&str>,
        trace: &Operation,
    ) -> Result<String, String> {
        self.read_slots_with(slots, Some(action), unit, trace, system_inventory, &Native)
    }

    #[cfg(all(
        not(test),
        feature = "usb",
        any(target_os = "linux", target_os = "macos", target_os = "windows")
    ))]
    pub(super) fn backup_native(
        &mut self,
        path: &Path,
        unit: Option<&str>,
        trace: &Operation,
    ) -> Result<String, String> {
        let slots: Vec<_> = Slot::all(&BankKind::ALL).collect();
        let (tones, result) = self.capture_slots(&slots, unit, trace, system_inventory, &Native)?;
        result.map_err(|failure| self.device_failure(failure))?;
        let library = tones
            .into_iter()
            .map(|tone| (tone.location.address(), tone.tone))
            .collect();
        LockerDrafts::default()
            .bundle(&library)?
            .save_copy(path)
            .map_err(|error| error.detail())?;
        Ok("Saved the PODxt Live backup bundle.\n".into())
    }

    // Native dispatch checks the owner switches. This entry point also accepts
    // scripted links so the block and release can be verified offline.
    pub(in crate::cli_device) fn store_with<B: Backend>(
        &mut self,
        slot: Option<Slot>,
        current: Option<Slot>,
        unit: Option<&str>,
        trace: &Operation,
        inventory: impl FnOnce() -> Result<Vec<Bridge>, String>,
        backend: &B,
    ) -> Result<String, String> {
        if self.stopped {
            return Err(STOPPED.into());
        }
        let action = PodxtAction::StoreSyncSlot;
        if self.prepared.is_none() || !self.matches_store_target(slot) {
            trace.podxt_command(action, INPUT, Disposition::Blocked);
            return Err("Prepare the queued block and confirm that same target.".into());
        }
        let current = current
            .map(|location| {
                let tone = self
                    .library
                    .get(&location.address())
                    .filter(|_| location.kind() == BankKind::Tones)
                    .ok_or("The current patch must be a loaded PODxt Live tone channel.")?;
                let draft = self
                    .staging
                    .slots
                    .get(&location.address())
                    .map(|entry| entry.candidate.clone());
                Ok::<_, String>(EditorSyncCurrent {
                    saved: StoredTone {
                        location,
                        tone: tone.clone(),
                    },
                    draft,
                })
            })
            .transpose()?;
        trace.podxt_command(action, INPUT, Disposition::Accepted);
        let result = run_podxt_store(|| {
            let prepared = self.prepared.take().expect("checked prepared block");
            workflow::with_locker_unit(
                &mut self.attachment,
                unit,
                trace,
                inventory,
                backend,
                |link| workflow::store_on(link, prepared, current, || backend.stopping(), trace),
            )
            .map_err(|failure| {
                if failure.state == State::Cancelled {
                    trace.podxt_command(PodxtAction::CancelSync, INPUT, Disposition::Cancelled);
                }
                self.device_failure(failure)
            })
        });
        match result {
            Ok((entries, reselection)) => {
                trace.podxt_command(action, INPUT, outcome(&reselection));
                let count = entries.len();
                for stored in entries {
                    self.library.insert(stored.location.address(), stored.tone);
                    self.staging.verified(stored.location);
                }
                let complete = self.staging.queue.is_empty();
                self.end(if complete {
                    Disposition::Applied
                } else {
                    Disposition::Cancelled
                });
                reselection?;
                Ok(format!(
                    "{count} slots acknowledged. {} slots still staged.\n",
                    self.staging.slots.len()
                ))
            }
            Err(error) => {
                trace.podxt_command(action, INPUT, Disposition::Failed);
                self.end(Disposition::Failed);
                Err(format!(
                    "Sync stopped. {error} {} unverified slots remain staged.",
                    self.staging.slots.len()
                ))
            }
        }
    }

    pub(super) fn device_failure(&mut self, failure: Failure) -> String {
        if matches!(
            failure.state,
            State::SlotStateUnknown | State::CleanupFailed | State::Incomplete
        ) {
            self.stopped = true;
            format!("{} {STOPPED}", failure.detail)
        } else {
            failure.detail
        }
    }
}
