//! Shared PODxt save-observation state and UI-independent wake callback.

use line6_devices::{
    family::podxt::{FollowNotice, Location, StoredTone, save_notification},
    midi::{Event, ReceiveObserver},
};
use std::{
    collections::{BTreeMap, VecDeque},
    sync::{Arc, Mutex, Weak},
    time::Instant,
};

#[derive(Default)]
pub struct SaveState {
    pub revision: u64,
    pub last_gap: u64,
    pub listener: Option<u64>,
    pub slots: BTreeMap<u16, u64>,
    pub follow: VecDeque<(Instant, FollowNotice)>,
    pub follow_wake: Option<Arc<dyn Fn() + Send + Sync>>,
}

impl SaveState {
    pub fn observes(&self, window: u64) -> bool {
        self.listener == Some(window) && self.last_gap == window
    }

    pub fn gap(&mut self, window: u64) {
        if window == self.last_gap {
            self.revision += 1;
            self.last_gap = self.revision;
        }
    }
}

/// State and logging owned by one device attachment.
pub trait SaveOwner: Send + Sync {
    fn save_state(&self) -> &Mutex<SaveState>;
    fn save_trace(&self) -> crate::session_log::Operation;
}

// These proofs bind addressed bytes to an uninterrupted listener window.
#[allow(dead_code)]
pub struct SavedSlotRefresh<T: SaveOwner> {
    ingress: Weak<T>,
    window: u64,
    slot: Location,
    last_save: Option<u64>,
}

#[cfg(not(test))]
pub struct FreshSavedSlot<T: SaveOwner> {
    refresh: SavedSlotRefresh<T>,
    stored: StoredTone,
}

#[cfg(test)]
pub struct FreshSavedSlot<T: SaveOwner> {
    refresh: SavedSlotRefresh<T>,
    pub stored: StoredTone,
}

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
impl<T: SaveOwner> FreshSavedSlot<T> {
    pub fn into_current(self, ingress: &T) -> Option<StoredTone> {
        self.refresh
            .matches(ingress, self.stored.location)
            .then_some(self.stored)
    }
}

#[allow(dead_code)]
impl<T: SaveOwner> SavedSlotRefresh<T> {
    pub fn matches(&self, ingress: &T, slot: Location) -> bool {
        if !std::ptr::eq(ingress, self.ingress.as_ptr()) || self.slot != slot {
            return false;
        }
        let state = ingress.save_state().lock().expect("PODxt save ingress");
        state.observes(self.window) && state.slots.get(&slot.address()).copied() == self.last_save
    }
}

impl<T: SaveOwner> FreshSavedSlot<T> {
    pub fn reconcile(
        ingress: &T,
        refresh: SavedSlotRefresh<T>,
        stored: StoredTone,
    ) -> Option<Self> {
        refresh
            .matches(ingress, stored.location)
            .then_some(Self { refresh, stored })
    }
    pub fn stored(&self) -> &StoredTone {
        &self.stored
    }
    pub fn matches(&self, ingress: &T, slot: Location) -> bool {
        self.refresh.matches(ingress, slot)
    }
}
#[cfg(not(test))]
pub struct SaveListener<T: SaveOwner> {
    ingress: Arc<T>,
    window: u64,
}

#[cfg(test)]
pub struct SaveListener<T: SaveOwner> {
    pub ingress: Arc<T>,
    window: u64,
}

impl<T: SaveOwner> SaveListener<T> {
    /// Start a fresh attachment-scoped observation window.
    pub fn begin(ingress: Arc<T>) -> Self {
        let window = {
            let mut state = ingress.save_state().lock().expect("PODxt save ingress");
            state.revision += 1;
            state.last_gap = state.revision;
            state.listener = Some(state.last_gap);
            state.last_gap
        };
        Self { ingress, window }
    }

    pub fn observe(&self, slot: Location) {
        self.observe_with(slot, || {});
    }

    #[cfg(test)]
    pub fn observe_with_test_hook(&self, slot: Location, after_arrival: impl FnOnce()) {
        self.observe_with(slot, after_arrival);
    }

    fn observe_with(&self, slot: Location, after_arrival: impl FnOnce()) {
        use crate::session_log::{Endpoint, PodxtSaveNotificationPhase as Phase};
        let trace = self.ingress.save_trace().child(Endpoint::Podxt);
        trace.podxt_save_notification(slot, Phase::Arrived);
        after_arrival();
        let mut state = self
            .ingress
            .save_state()
            .lock()
            .expect("PODxt save ingress");
        if state.observes(self.window) {
            state.revision += 1;
            let revision = state.revision;
            state.slots.insert(slot.address(), revision);
            trace.podxt_save_notification(slot, Phase::Completed);
        } else {
            trace.podxt_save_notification(slot, Phase::Discarded);
        }
    }

    #[cfg(any(test, target_os = "linux", target_os = "macos", target_os = "windows"))]
    pub fn observe_follow(&self, notice: FollowNotice, now: Instant) {
        let repaint = {
            let mut state = self
                .ingress
                .save_state()
                .lock()
                .expect("PODxt save ingress");
            if !state.observes(self.window) {
                return;
            }
            let Some(repaint) = state.follow_wake.clone() else {
                return;
            };
            if state.follow.len() == 1024 {
                // Losing input also invalidates the covered recall data.
                state.follow.clear();
                state.gap(self.window);
            } else {
                state.follow.push_back((now, notice));
            }
            repaint
        };
        repaint();
    }

    /// Capture the window and slot epoch before sending the addressed read.
    /// Only call with an open, caught-up save observer on the read's verified
    /// attachment. End the window on any coverage gap, ambiguous input or
    /// write whose effects are not covered by save observation.
    #[allow(dead_code)]
    pub fn begin_saved_slot_refresh(&self, slot: Location) -> Option<SavedSlotRefresh<T>> {
        let state = self
            .ingress
            .save_state()
            .lock()
            .expect("PODxt save ingress");
        state.observes(self.window).then(|| SavedSlotRefresh {
            ingress: Arc::downgrade(&self.ingress),
            window: self.window,
            slot,
            last_save: state.slots.get(&slot.address()).copied(),
        })
    }

    /// A checked playing-tone result can finish after passive coverage ends,
    /// but must be discarded after the attachment observation is revoked.
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
    pub fn covers_stream(&self) -> bool {
        self.ingress
            .save_state()
            .lock()
            .expect("PODxt save ingress")
            .observes(self.window)
    }

    pub fn is_current(&self) -> bool {
        self.ingress
            .save_state()
            .lock()
            .expect("PODxt save ingress")
            .listener
            == Some(self.window)
    }

    pub fn gap(&self) {
        self.ingress
            .save_state()
            .lock()
            .expect("PODxt save ingress")
            .gap(self.window);
    }
}

impl<T: SaveOwner> ReceiveObserver for SaveListener<T> {
    fn event(&self, event: &Event) {
        if let Event::Sysex(frame) = event
            && frame.len() == 9
            && frame.starts_with(&[0xf0, 0x00, 0x01, 0x0c, 0x03, 0x24])
        {
            match save_notification(frame) {
                Some(slot) => self.observe(slot),
                None => self.gap(),
            }
        }
    }

    fn gap(&self) {
        self.gap();
    }
}

impl<T: SaveOwner> Drop for SaveListener<T> {
    fn drop(&mut self) {
        self.gap();
    }
}
