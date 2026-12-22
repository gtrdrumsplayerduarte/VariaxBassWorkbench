//! Compile-time safety gates for physical device operations.
//!
//! On 2026-11-23 the owner released the hardware gates (G1–G7) by direct permission,
//! after all earlier owner-run tests passed, so that the next owner-run test
//! can write to stored banks on the Variax and the PODxt Live. Every lock
//! below is therefore open. The gate structure stays: each device path still
//! names its gate and goes through [`run_if_unlocked`], so a gate can be closed
//! again by setting its constant back to `true`. There is no runtime,
//! command-line, GUI, or test switch that changes these constants. The user
//! runs device operations. Agents do not. Test builds do not open a USB device.

use line6_devices::family::spider_v::{self, Member};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Gate {
    OsDiscovery,
    IdentityRequest,
    CurrentSettingsRead,
    DeviceCheckCurrentSettingsRead,
    AudioCapture,
    FullBackupRead,
    /// Device-check library backup only. The editor and every other path stay
    /// behind [`G5_FULL_BACKUP_READ_LOCKED`].
    DeviceCheckBackup,
    EditBufferWrite,
    /// Device-check try: change the active PODxt Live tone, read it back, then
    /// put the original values back. Does not store the tone.
    DeviceCheckLiveTest,
    /// Leave a verified edit in the active PODxt Live tone. Separate from the try.
    KeepLiveEdit,
    /// Device-check saved-tone selection. Does not store a tone.
    DeviceCheckChannel,
    StoreRestore,
}

// Switch path: G1 OS discovery
/// Open: owner's direct permission for G1 (g1.md section 5, #125).
pub const G1_OS_DISCOVERY_LOCKED: bool = false;
// Switch path: G2 Variax identification through PODxt Live
/// Open: owner's direct permission on 2026-11-22 for the Variax 600 identity
/// request through the PODxt Live, for any user, following
/// `docs/hardware-gates/g2.md`. No later gate opens until this one has worked.
/// #114 stays open. The user runs the check. Agents do not.
pub const G2_IDENTITY_REQUEST_LOCKED: bool = false;
// Switch path: Spider V30 first identity
/// Owner approved the Linux identity-only card on 2026-12-21 (#542, issuecomment-7929597178).
pub const SPIDER_V30_IDENTITY_APPROVED: bool = true;

// Switch path: Spider V60 first identity
/// Owner approved family identity after the V30 passed (#542, issuecomment-7929624349).
pub const SPIDER_V60_IDENTITY_APPROVED: bool = true;
// Switch path: Spider V120 first identity
/// Owner approved family identity after the V30 passed (#542, issuecomment-7929624349).
pub const SPIDER_V120_IDENTITY_APPROVED: bool = true;
// Switch path: Spider V240 first identity
/// Owner approved family identity after the V30 passed (#542, issuecomment-7929624349).
pub const SPIDER_V240_IDENTITY_APPROVED: bool = true;
// Switch path: Spider V240HC first identity
/// Owner approved family identity after the V30 passed (#542, issuecomment-7929624349).
pub const SPIDER_V240HC_IDENTITY_APPROVED: bool = true;
// Switch path: Spider V20 first identity
/// Owner approved family identity after the V30 passed (#542, issuecomment-7929624349).
pub const SPIDER_V20_IDENTITY_APPROVED: bool = true;

pub const fn spider_identity_approved(member: Member) -> bool {
    match member {
        Member::V30 => SPIDER_V30_IDENTITY_APPROVED,
        Member::V60 => SPIDER_V60_IDENTITY_APPROVED,
        Member::V120 => SPIDER_V120_IDENTITY_APPROVED,
        Member::V240 => SPIDER_V240_IDENTITY_APPROVED,
        Member::V240HC => SPIDER_V240HC_IDENTITY_APPROVED,
        Member::V20 => SPIDER_V20_IDENTITY_APPROVED,
    }
}

/// G2 admission for the selected member before the attachment is opened.
pub fn run_spider_identity<L: spider_v::IdentityLink>(
    member: Member,
    open: impl FnOnce() -> Result<L, String>,
    log: &mut dyn line6_devices::session::Log,
    stop_requested: impl Fn() -> bool,
) -> Result<spider_v::IdentityReport, String> {
    if !spider_identity_approved(member) {
        return Err(format!(
            "{} identity is unavailable in this build.",
            member.name()
        ));
    }
    run_if_unlocked(Gate::IdentityRequest, || {
        let link = open()?;
        Ok(spider_v::identify_member(
            member,
            link,
            &SpiderIdentityPolicy(member),
            log,
            stop_requested,
        ))
    })
}

pub fn run_spider_v30_identity<L: spider_v::IdentityLink>(
    open: impl FnOnce() -> Result<L, String>,
    log: &mut dyn line6_devices::session::Log,
    stop_requested: impl Fn() -> bool,
) -> Result<spider_v::IdentityReport, String> {
    run_spider_identity(Member::V30, open, log, stop_requested)
}

struct SpiderIdentityPolicy(Member);

impl line6_devices::gate::GatePolicy for SpiderIdentityPolicy {
    fn allows(&self, operation: line6_devices::gate::Operation) -> bool {
        spider_identity_approved(self.0)
            && !is_locked(Gate::IdentityRequest)
            && operation == self.0.operation()
    }
}

// Switch path: G3 editor fetch and change check
/// The editor fetch and change check. Released 2026-11-23.
pub const G3_CURRENT_SETTINGS_READ_LOCKED: bool = false;
// Switch path: G3 Device Check step 3 current settings read
/// The approved Device check step 3 procedure has its own compile-time lock.
pub const G3_DEVICE_CHECK_READ_LOCKED: bool = false;
// Switch path: G4 audio capture gate
/// Released 2026-11-23 with every other gate.
pub const G4_AUDIO_CAPTURE_LOCKED: bool = false;
// Switch path: G5 full library backup read
/// Released 2026-11-23 with every other gate.
pub const G5_FULL_BACKUP_READ_LOCKED: bool = false;
// Switch path: G5 Device Check Variax and PODxt Live library backups
/// Open for the Device check backup choices only. The owner asked for the
/// Variax and PODxt Live library backups from `tools/device-controls` to be
/// in the app. The Variax backup sends program changes so it can read each
/// stored preset, then tries to switch back. It does not store anything.
/// The PODxt Live backup reads stored tones and setups by memory location
/// and does not change the current tone. Step 4 stays off. Agents do not
/// run it.
pub const G5_DEVICE_CHECK_BACKUP_LOCKED: bool = false;
// Switch path: G6 working-buffer writes
/// Released 2026-11-23 with every other gate.
pub const G6_EDIT_BUFFER_WRITE_LOCKED: bool = false;
// Switch path: Variax editor working-buffer live editing
/// Working-buffer live editing is open for the first owner run (#410 decision 1).
pub const VARIAX_LIVE_EDIT_SEND_LOCKED: bool = false;
// Switch path: Variax single-message stored preset selection
/// Single-message preset selection is open for the first owner run (#410 decision 1).
pub const VARIAX_PRESET_SELECT_LOCKED: bool = false;
pub const VARIAX_PRESET_SELECT_LOCK_REASON: &str =
    "Guitar preset switching is closed pending its first owner rig test.";

pub fn run_variax_preset_select<T>(run: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    if VARIAX_PRESET_SELECT_LOCKED {
        return Err(VARIAX_PRESET_SELECT_LOCK_REASON.into());
    }
    run_if_unlocked(Gate::EditBufferWrite, || {
        run_if_unlocked(Gate::OsDiscovery, || {
            run_if_unlocked(Gate::IdentityRequest, run)
        })
    })
}

pub struct VariaxPresetSelectPolicy;

impl line6_devices::gate::GatePolicy for VariaxPresetSelectPolicy {
    fn allows(&self, operation: line6_devices::gate::Operation) -> bool {
        operation == line6_devices::gate::Operation::VariaxPresetSwitch
            && !is_locked(Gate::EditBufferWrite)
    }
}
// Switch path: Windows Variax USB Interface through WinUSB
/// The standalone Variax USB Interface on Windows, opened through libusb with
/// the WinUSB driver installed for it. Closed until the owner accepts the
/// first Windows hardware run (#262). Local test builds may open it.
pub const WINDOWS_VARIAX_USB_INTERFACE_LOCKED: bool = false;
pub const WINDOWS_VARIAX_USB_INTERFACE_LOCK_REASON: &str =
    "The Windows Variax USB Interface route is closed pending its first owner rig test.";

/// Run a Windows Variax USB Interface step only while its switch is open.
pub fn run_windows_variax_interface<T>(
    run: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    if WINDOWS_VARIAX_USB_INTERFACE_LOCKED {
        return Err(WINDOWS_VARIAX_USB_INTERFACE_LOCK_REASON.into());
    }
    run()
}

// Switch path: Variax checked CLI slot recall
/// Checked CLI recall still requires native slot evidence and extra reads
/// outside the original preset selection (#358, #389).
pub const VARIAX_CHECKED_RECALL_LOCKED: bool = true;

// Switch path: Variax linked-recall probe
/// The bounded linked-recall probe adds guitar readback and a checked return
/// beyond the original channel-selection flow (#358, #389).
pub const VARIAX_LINKED_RECALL_LOCKED: bool = true;

// Switch path: G6 Device Check PODxt Live tone try
/// Open for the Device check tone try only. The try changes a few PODxt Live
/// controls, reads them back, and puts the original values back. It does not
/// store the tone. The stomp is not one of those controls. Agents do not run it.
pub const G6_DEVICE_CHECK_LIVE_TEST_LOCKED: bool = false;
// Switch path: G6 keep a verified edit in the active PODxt Live tone
/// Leaving a verified edit in the active tone. Its own gate. Released 2026-11-23.
pub const G6_KEEP_LIVE_EDIT_LOCKED: bool = false;
// Switch path: G6 Device Check saved-tone switch
/// Open for the Device check saved-tone switch only. It selects a stored tone
/// the way the footswitch does, and only when the current tone already matches
/// one saved tone. It does not store anything. Agents do not run it.
pub const G6_DEVICE_CHECK_CHANNEL_LOCKED: bool = false;
// Switch path: G7 stored-bank writes and restore
/// Stored-bank writes and restore. Released 2026-11-23 for the owner-run
/// bank-write tests; each write path still goes through this gate.
pub const G7_STORE_RESTORE_LOCKED: bool = false;

pub const fn is_locked(gate: Gate) -> bool {
    match gate {
        Gate::OsDiscovery => G1_OS_DISCOVERY_LOCKED,
        Gate::IdentityRequest => G2_IDENTITY_REQUEST_LOCKED,
        Gate::CurrentSettingsRead => G3_CURRENT_SETTINGS_READ_LOCKED,
        Gate::DeviceCheckCurrentSettingsRead => G3_DEVICE_CHECK_READ_LOCKED,
        Gate::AudioCapture => G4_AUDIO_CAPTURE_LOCKED,
        Gate::FullBackupRead => G5_FULL_BACKUP_READ_LOCKED,
        Gate::DeviceCheckBackup => G5_DEVICE_CHECK_BACKUP_LOCKED,
        Gate::EditBufferWrite => G6_EDIT_BUFFER_WRITE_LOCKED,
        Gate::DeviceCheckLiveTest => G6_DEVICE_CHECK_LIVE_TEST_LOCKED,
        Gate::KeepLiveEdit => G6_KEEP_LIVE_EDIT_LOCKED,
        Gate::DeviceCheckChannel => G6_DEVICE_CHECK_CHANNEL_LOCKED,
        Gate::StoreRestore => G7_STORE_RESTORE_LOCKED,
    }
}

/// Run an operation only when its compile-time gate is open.
///
/// Live adapter call sites use this around discovery/open and device I/O. The
/// closure is never invoked for a locked gate.
pub fn run_if_unlocked<T>(
    gate: Gate,
    operation: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    run_unless_locked(is_locked(gate), gate, operation)
}

/// Admission shared by the Workbench Live channel switch and the device CLI.
pub fn run_podxt_recall<T>(run: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    run_if_unlocked(Gate::CurrentSettingsRead, || {
        run_if_unlocked(Gate::DeviceCheckChannel, || {
            run_if_unlocked(Gate::FullBackupRead, run)
        })
    })
}

/// Family operations admitted for Workbench Live channel recall.
pub fn podxt_recall_allows(operation: line6_devices::gate::Operation) -> bool {
    use line6_devices::gate::Operation::*;
    match operation {
        PodxtIdentity | PodxtRead | PodxtGlobalRead | PodxtPackQuery => {
            !is_locked(Gate::CurrentSettingsRead)
        }
        PodxtLibraryRead => !is_locked(Gate::FullBackupRead),
        PodxtChannelSwitch => !is_locked(Gate::DeviceCheckChannel),
        _ => false,
    }
}

// Switch path: PODxt Live single-tone store
// #450 opens the #222 single-tone store with its verified backup.
pub const STORE_OWNER_APPROVED: bool = true;
pub const PODXT_STORE_APPROVAL_REQUIRED: &str =
    "This PODxt store path is disabled in this build. Backup verification is available offline.";

// Switch path: PODxt Live current-tone store and Tone Locker Sync
// #450 opens current-tone store and the original Tone Locker write block.
pub const PODXT_REPLACEMENT_STORE_OWNER_APPROVED: bool = true;

pub const fn podxt_replacement_store_approved() -> bool {
    STORE_OWNER_APPROVED && PODXT_REPLACEMENT_STORE_OWNER_APPROVED
}

/// Gate admission for the existing Workbench PODxt single-slot store.
pub fn run_podxt_store<T>(run: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    run_if_unlocked(Gate::StoreRestore, || {
        run_if_unlocked(Gate::FullBackupRead, || {
            run_if_unlocked(Gate::OsDiscovery, || {
                run_if_unlocked(Gate::CurrentSettingsRead, run)
            })
        })
    })
}

pub struct PodxtStorePolicy;

impl line6_devices::gate::GatePolicy for PodxtStorePolicy {
    fn allows(&self, operation: line6_devices::gate::Operation) -> bool {
        use line6_devices::gate::Operation::*;
        match operation {
            PodxtIdentity => !is_locked(Gate::CurrentSettingsRead),
            PodxtLibraryRead => !is_locked(Gate::FullBackupRead),
            PodxtStoreRestore => !is_locked(Gate::StoreRestore),
            _ => false,
        }
    }
}

/// Sync keeps its store approval and additionally applies the appropriate
/// gate to the original post-commit current-patch selection.
pub struct PodxtLockerStorePolicy;

impl line6_devices::gate::GatePolicy for PodxtLockerStorePolicy {
    fn allows(&self, operation: line6_devices::gate::Operation) -> bool {
        use line6_devices::gate::Operation::*;
        match operation {
            PodxtChannelSwitch => !is_locked(Gate::DeviceCheckChannel),
            PodxtEditBufferWrite | PodxtKeepEditBufferChanges => PodxtEditorWrite.allows(operation),
            _ => PodxtStorePolicy.allows(operation),
        }
    }
}

/// Family operations permitted by the editor's stored-guitar recall path.
pub fn variax_recall_allows(operation: line6_devices::gate::Operation) -> bool {
    use line6_devices::gate::Operation::*;
    match operation {
        VariaxIdentity => !is_locked(Gate::IdentityRequest),
        VariaxRead => !is_locked(Gate::CurrentSettingsRead),
        VariaxPresetSwitch => !is_locked(Gate::EditBufferWrite),
        _ => false,
    }
}

fn run_unless_locked<T>(
    locked: bool,
    gate: Gate,
    operation: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    if locked {
        return Err(format!(
            "hardware gate {gate:?} is locked; no device operation was attempted"
        ));
    }
    operation()
}

/// Shared transport admission for the PODxt Live panel and its CLI controls.
pub struct PodxtEditorRead;

impl line6_devices::gate::GatePolicy for PodxtEditorRead {
    fn allows(&self, operation: line6_devices::gate::Operation) -> bool {
        use line6_devices::gate::Operation::*;
        matches!(
            operation,
            PodxtIdentity | PodxtRead | PodxtGlobalRead | PodxtPackQuery
        ) && !is_locked(Gate::CurrentSettingsRead)
    }
}

pub struct PodxtEditorWrite;

impl PodxtEditorWrite {
    pub fn admitted() -> bool {
        !is_locked(Gate::EditBufferWrite) && !is_locked(Gate::KeepLiveEdit)
    }

    pub fn run<T>(operation: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
        run_if_unlocked(Gate::EditBufferWrite, || {
            run_if_unlocked(Gate::KeepLiveEdit, operation)
        })
    }
}

impl line6_devices::gate::GatePolicy for PodxtEditorWrite {
    fn allows(&self, operation: line6_devices::gate::Operation) -> bool {
        use line6_devices::gate::Operation::*;
        match operation {
            PodxtEditBufferWrite | PodxtAdditionalEditBufferWrite => {
                !is_locked(Gate::EditBufferWrite)
            }
            PodxtKeepEditBufferChanges => !is_locked(Gate::KeepLiveEdit),
            _ => PodxtEditorRead.allows(operation),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL_GATES: [Gate; 12] = [
        Gate::OsDiscovery,
        Gate::IdentityRequest,
        Gate::CurrentSettingsRead,
        Gate::DeviceCheckCurrentSettingsRead,
        Gate::AudioCapture,
        Gate::FullBackupRead,
        Gate::DeviceCheckBackup,
        Gate::EditBufferWrite,
        Gate::DeviceCheckLiveTest,
        Gate::KeepLiveEdit,
        Gate::DeviceCheckChannel,
        Gate::StoreRestore,
    ];

    #[test]
    fn every_gate_is_released_by_the_owner() {
        const {
            assert!(!G1_OS_DISCOVERY_LOCKED);
            assert!(!G2_IDENTITY_REQUEST_LOCKED);
            assert!(!G3_CURRENT_SETTINGS_READ_LOCKED);
            assert!(!G3_DEVICE_CHECK_READ_LOCKED);
            assert!(!G4_AUDIO_CAPTURE_LOCKED);
            assert!(!G5_FULL_BACKUP_READ_LOCKED);
            assert!(!G5_DEVICE_CHECK_BACKUP_LOCKED);
            assert!(!G6_EDIT_BUFFER_WRITE_LOCKED);
            assert!(!G6_DEVICE_CHECK_LIVE_TEST_LOCKED);
            assert!(!G6_KEEP_LIVE_EDIT_LOCKED);
            assert!(!G6_DEVICE_CHECK_CHANNEL_LOCKED);
            assert!(!G7_STORE_RESTORE_LOCKED);
        }
        // The closures only flip a flag: no device, file or OS access.
        for gate in ALL_GATES {
            assert!(!is_locked(gate), "{gate:?} is released");
            let mut ran = false;
            let result = run_if_unlocked(gate, || {
                ran = true;
                Ok(())
            });
            assert!(result.is_ok() && ran, "{gate:?} must run its closure");
        }
    }

    #[test]
    fn a_locked_gate_never_runs_its_operation() {
        for gate in ALL_GATES {
            let mut reached = false;
            let result = run_unless_locked(true, gate, || {
                reached = true;
                Ok(())
            });
            assert!(result.is_err(), "{gate:?} must reject the operation");
            assert!(!reached, "{gate:?} reached a device action");
        }
    }
}
