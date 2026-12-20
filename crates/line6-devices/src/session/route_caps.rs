//! Workflow capabilities of the routes selected by the native adapters.

use super::RouteClass;
use std::time::Duration;

mod workbench_hd;
pub use workbench_hd::WorkbenchHdCaps;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LibrarySyncMode {
    Scoped,
    Held,
}

/// The attachment evidence required to start a Variax library refresh.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LibraryRefreshMode {
    VerifiedAttachment,
    VerifiedRegistryGeneration,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VariaxFollowMode {
    Open,
    CompanionOnly,
    None,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PodxtFollowMode {
    UsbListen,
    OrderedIngress,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PodxtMidi {
    Alsa,
    UsbInterface0,
}

/// The workflow support of a known route. Callers still check their gates,
/// attachment, lease, and receiver state.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RouteCaps {
    pub working_buffer_read: bool,
    pub library_sync: Option<LibrarySyncMode>,
    pub variax_library_refresh: Option<LibraryRefreshMode>,
    pub variax_follow: VariaxFollowMode,
    /// Established Workbench HD host behavior. An HD connection still needs
    /// independent identity, transport and operation support.
    pub workbench_hd: Option<WorkbenchHdCaps>,
    pub podxt_follow: Option<PodxtFollowMode>,
    pub podxt_midi: Option<PodxtMidi>,
    /// Scoped diagnostic reads publish their result only after checked close.
    pub podxt_read_visible_after_close: bool,
    pub kernel_driver_recovery: bool,
    /// Delay before a second request in discovery flows that allow a silence retry.
    pub variax_identity_silence: Option<Duration>,
    /// Whether startup and checked CLI discovery use the orphan-tail resend.
    pub podxt_identity_orphan_resend: bool,
}

impl RouteCaps {
    const UNSUPPORTED: Self = Self {
        working_buffer_read: false,
        library_sync: None,
        variax_library_refresh: None,
        variax_follow: VariaxFollowMode::None,
        workbench_hd: None,
        podxt_follow: None,
        podxt_midi: None,
        podxt_read_visible_after_close: false,
        kernel_driver_recovery: false,
        variax_identity_silence: None,
        podxt_identity_orphan_resend: false,
    };
}

impl RouteClass {
    pub const fn capabilities(self) -> RouteCaps {
        match self {
            Self::LinuxVariaxViaPodxtUsb => RouteCaps {
                working_buffer_read: true,
                library_sync: Some(LibrarySyncMode::Scoped),
                variax_library_refresh: Some(LibraryRefreshMode::VerifiedAttachment),
                variax_follow: VariaxFollowMode::Open,
                kernel_driver_recovery: true,
                ..RouteCaps::UNSUPPORTED
            },
            Self::MacVariaxViaPodxtUsb => RouteCaps {
                working_buffer_read: true,
                library_sync: Some(LibrarySyncMode::Held),
                variax_library_refresh: Some(LibraryRefreshMode::VerifiedRegistryGeneration),
                variax_follow: VariaxFollowMode::CompanionOnly,
                variax_identity_silence: Some(Duration::from_secs(2)),
                ..RouteCaps::UNSUPPORTED
            },
            Self::LinuxPodxtRawMidi => RouteCaps {
                podxt_follow: Some(PodxtFollowMode::OrderedIngress),
                podxt_midi: Some(PodxtMidi::Alsa),
                podxt_read_visible_after_close: true,
                ..RouteCaps::UNSUPPORTED
            },
            // The scoped Mac USB adapter admits only PODxt Live interfaces
            // 0 and 1. Interface 1 has its own route class above.
            Self::MacUsbInterrupt => RouteCaps {
                podxt_follow: Some(PodxtFollowMode::UsbListen),
                podxt_midi: Some(PodxtMidi::UsbInterface0),
                podxt_identity_orphan_resend: true,
                ..RouteCaps::UNSUPPORTED
            },
            Self::MacPodxtInterrupt => RouteCaps {
                podxt_follow: Some(PodxtFollowMode::OrderedIngress),
                podxt_midi: Some(PodxtMidi::UsbInterface0),
                ..RouteCaps::UNSUPPORTED
            },
            // WinUSB exposes the same exact bus/port/address attachment that
            // the Linux route verifies, so the Windows route reuses its modes.
            Self::LinuxVariaxUsbInterface | Self::WindowsVariaxUsbInterface => RouteCaps {
                working_buffer_read: true,
                library_sync: Some(LibrarySyncMode::Scoped),
                variax_library_refresh: Some(LibraryRefreshMode::VerifiedAttachment),
                variax_follow: VariaxFollowMode::Open,
                workbench_hd: Some(WorkbenchHdCaps::USB_INTERFACE),
                ..RouteCaps::UNSUPPORTED
            },
            Self::MacVariaxUsbInterface => RouteCaps {
                working_buffer_read: true,
                library_sync: Some(LibrarySyncMode::Held),
                variax_library_refresh: Some(LibraryRefreshMode::VerifiedRegistryGeneration),
                variax_follow: VariaxFollowMode::Open,
                workbench_hd: Some(WorkbenchHdCaps::USB_INTERFACE),
                ..RouteCaps::UNSUPPORTED
            },
            Self::PodHdVdi => RouteCaps {
                workbench_hd: Some(WorkbenchHdCaps::POD_HD),
                ..RouteCaps::UNSUPPORTED
            },
            Self::HelixVdi => RouteCaps {
                workbench_hd: Some(WorkbenchHdCaps::HELIX),
                ..RouteCaps::UNSUPPORTED
            },
            Self::Unspecified
            | Self::LinuxUsbInterrupt
            | Self::LinuxVariaxViaPodxtRawMidi
            | Self::LinuxSpiderV30RawMidi
            | Self::LinuxSpiderVRawMidi
            | Self::MacVariaxViaPodxtInterrupt
            | Self::WindowsWinMm => RouteCaps::UNSUPPORTED,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variax_capabilities_preserve_the_scoped_and_companion_routes() {
        let linux = RouteClass::LinuxVariaxViaPodxtUsb.capabilities();
        let macos = RouteClass::MacVariaxViaPodxtUsb.capabilities();
        for caps in [linux, macos] {
            assert!(caps.working_buffer_read);
            assert_eq!(caps.podxt_midi, None);
            assert_eq!(caps.podxt_follow, None);
            assert!(!caps.podxt_identity_orphan_resend);
        }
        assert_eq!(linux.library_sync, Some(LibrarySyncMode::Scoped));
        assert_eq!(
            linux.variax_library_refresh,
            Some(LibraryRefreshMode::VerifiedAttachment)
        );
        assert_eq!(linux.variax_follow, VariaxFollowMode::Open);
        assert!(linux.kernel_driver_recovery);
        assert_eq!(linux.variax_identity_silence, None);

        assert_eq!(macos.library_sync, Some(LibrarySyncMode::Held));
        assert_eq!(
            macos.variax_library_refresh,
            Some(LibraryRefreshMode::VerifiedRegistryGeneration)
        );
        assert_eq!(macos.variax_follow, VariaxFollowMode::CompanionOnly);
        assert!(!macos.kernel_driver_recovery);
        assert_eq!(macos.variax_identity_silence, Some(Duration::from_secs(2)));
    }

    #[test]
    fn podxt_capabilities_distinguish_ordered_ingress_and_scoped_usb_listen() {
        let linux = RouteClass::LinuxPodxtRawMidi.capabilities();
        let macos_scoped = RouteClass::MacUsbInterrupt.capabilities();
        let macos_ordered = RouteClass::MacPodxtInterrupt.capabilities();
        for caps in [linux, macos_scoped, macos_ordered] {
            assert!(!caps.working_buffer_read);
            assert_eq!(caps.library_sync, None);
            assert_eq!(caps.variax_library_refresh, None);
            assert_eq!(caps.variax_follow, VariaxFollowMode::None);
            assert_eq!(caps.variax_identity_silence, None);
            assert!(!caps.kernel_driver_recovery);
        }
        assert_eq!(linux.podxt_midi, Some(PodxtMidi::Alsa));
        assert_eq!(linux.podxt_follow, Some(PodxtFollowMode::OrderedIngress));
        assert!(linux.podxt_read_visible_after_close);
        assert!(!linux.podxt_identity_orphan_resend);

        assert_eq!(macos_scoped.podxt_midi, Some(PodxtMidi::UsbInterface0));
        assert_eq!(macos_scoped.podxt_follow, Some(PodxtFollowMode::UsbListen));
        assert!(!macos_scoped.podxt_read_visible_after_close);
        assert!(macos_scoped.podxt_identity_orphan_resend);

        assert_eq!(macos_ordered.podxt_midi, Some(PodxtMidi::UsbInterface0));
        assert_eq!(
            macos_ordered.podxt_follow,
            Some(PodxtFollowMode::OrderedIngress)
        );
        assert!(!macos_ordered.podxt_read_visible_after_close);
        assert!(!macos_ordered.podxt_identity_orphan_resend);
    }

    #[test]
    fn unsupported_routes_advertise_no_workflow_capabilities() {
        for route in [
            RouteClass::Unspecified,
            RouteClass::LinuxUsbInterrupt,
            RouteClass::LinuxVariaxViaPodxtRawMidi,
            RouteClass::MacVariaxViaPodxtInterrupt,
            RouteClass::WindowsWinMm,
        ] {
            assert_eq!(route.capabilities(), RouteCaps::UNSUPPORTED);
        }
    }
}
