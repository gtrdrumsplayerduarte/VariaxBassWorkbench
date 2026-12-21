//! Device operations and the caller's policy for them.
//!
//! The crate names operations; the application decides which are allowed.
//! The main app maps them onto its compile-time hardware gates; the probe
//! tool uses the owner's grants recorded in its own source.
//!
//! Register a new family capability in [`Operation`] and have the family's
//! request return that operation. Map it to an existing authorized gate
//! in each caller's policy, or explicitly deny it. Keep the request and its
//! link descriptor in the family and test both policy and path refusal.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    /// Universal identity request to a Variax through the PODxt Live.
    VariaxIdentity,
    /// Variax current-preset metadata read: session on, two blocks, session off.
    VariaxRead,
    /// Variax selected-bank name query (G5).
    VariaxBankNameRead,
    /// Read a Variax program by index (G5).
    VariaxSlotRead,
    /// Enable and release PODxt Live Variax messages for a library read (G5).
    VariaxLibraryBridge,
    /// Universal identity request to a PODxt-family device.
    PodxtIdentity,
    /// Spider V30 first MIDI identity inquiry (G2).
    SpiderV30Identity,
    /// First MIDI identity inquiry for another verified Spider V member (G2).
    SpiderVIdentity,
    /// PODxt-family current tone (edit buffer) dump request.
    PodxtRead,
    /// PODxt-family stored tone/setup dump request by memory location
    /// (full library read; does not change the active tone).
    PodxtLibraryRead,
    /// Program change to the Variax: switches the guitar's active preset.
    VariaxPresetSwitch,
    /// Workbench HD identity, setup and guitar model query.
    WorkbenchHdIdentity,
    /// Workbench HD program change.
    WorkbenchHdPresetSwitch,
    /// Workbench HD library read, currently exercised only by offline fakes.
    WorkbenchHdLibraryRead,
    /// Variax edit-buffer transfer and live edits (G6).
    VariaxEditBufferWrite,
    /// Variax slot store and bank rename (G7).
    VariaxStoreRestore,
    /// PODxt saved-tone slot write and block commit (G7).
    PodxtStoreRestore,
    /// PODxt-family installed model-pack query (`03 0E`), read-only.
    PodxtPackQuery,
    /// PODxt-family edit-buffer write (G6): a controller change that alters
    /// the active tone only. Nothing here stores to memory.
    PodxtEditBufferWrite,
    /// PODxt Live item 2 edit-buffer settings (G6), including model and timing changes.
    PodxtAdditionalEditBufferWrite,
    /// Leave verified PODxt Live edits in the active tone for an editor.
    PodxtKeepEditBufferChanges,
    /// PODxt-family program change: selects the playing channel (like the
    /// footswitch). Discards unsaved edits; stores nothing.
    PodxtChannelSwitch,
    /// Workbench close: release PODxt Live Variax computer control.
    PodxtVariaxControlRelease,
    /// Temporary Variax model selection through a PODxt Live tone.
    PodxtLinkedVariaxModelEdit,
    /// PODxt-family global value query (`03 57 id`), read-only: tuner note and
    /// deviation, current channel, edited flag, knob mode and similar.
    PodxtGlobalRead,
    /// PODxt-family tuner mode on/off (CC 69), a live state change.
    PodxtTunerMode,
}

pub trait GatePolicy {
    fn allows(&self, operation: Operation) -> bool;
}

/// Allows nothing. Useful default and test policy.
pub struct AllClosed;

impl GatePolicy for AllClosed {
    fn allows(&self, _: Operation) -> bool {
        false
    }
}
