//! Open the native Variax editor route with its checked claim boundary.

use crate::session::RouteClass;
#[cfg(all(
    not(test),
    any(target_os = "linux", target_os = "macos", target_os = "windows")
))]
use {super::UsbInterfaceLink, crate::device_lock::DeviceLock};

/// Native route offered for a Variax editor attachment. Preflight can read
/// its capabilities before checking the attachment generation or opening USB.
#[cfg(target_os = "linux")]
pub const EDITOR_ROUTE: RouteClass = RouteClass::LinuxVariaxViaPodxtUsb;
#[cfg(target_os = "macos")]
pub const EDITOR_ROUTE: RouteClass = RouteClass::MacVariaxViaPodxtUsb;
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub const EDITOR_ROUTE: RouteClass = RouteClass::Unspecified;

/// Native route offered when the guitar uses its own USB Interface.
#[cfg(target_os = "linux")]
pub const STANDALONE_ROUTE: RouteClass = RouteClass::LinuxVariaxUsbInterface;
#[cfg(target_os = "macos")]
pub const STANDALONE_ROUTE: RouteClass = RouteClass::MacVariaxUsbInterface;
#[cfg(target_os = "windows")]
pub const STANDALONE_ROUTE: RouteClass = RouteClass::WindowsVariaxUsbInterface;
#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
pub const STANDALONE_ROUTE: RouteClass = RouteClass::Unspecified;

#[derive(Debug)]
pub struct OpenFailure {
    pub message: String,
    pub cleanup_uncertain: bool,
}

/// Open interface 1 on the caller's rig lease. The editor supplies its
/// cancellation and linked-generation check at the native claim boundary.
#[cfg(all(not(test), any(target_os = "linux", target_os = "macos")))]
pub fn open_checked<'rig>(
    rig: &'rig DeviceLock,
    path: &str,
    address: u8,
    registry_id: Option<u64>,
    verify: impl Fn() -> Result<(), String>,
) -> Result<UsbInterfaceLink<&'rig DeviceLock>, OpenFailure> {
    #[cfg(target_os = "linux")]
    {
        let _ = registry_id;
        open_scoped(verify, |before_claim| {
            UsbInterfaceLink::open_variax_attachment_borrowed_checked(
                path,
                address,
                rig,
                before_claim,
            )
        })
    }
    #[cfg(target_os = "macos")]
    {
        use super::macos::{Attachment, open_ready_variax_before_claim};

        open_exact_generation(registry_id, verify, |registry_id, before_claim| {
            let expected = Attachment {
                path: path.into(),
                address,
            };
            open_ready_variax_before_claim(rig, registry_id, &expected, before_claim)
        })
    }
}

/// Windows has no PODxt Live route: the relayed interface 1 never opens.
/// The standalone Variax USB Interface uses its own opener.
#[cfg(all(not(test), target_os = "windows"))]
pub fn open_checked<'rig>(
    _rig: &'rig DeviceLock,
    _path: &str,
    _address: u8,
    _registry_id: Option<u64>,
    _verify: impl Fn() -> Result<(), String>,
) -> Result<UsbInterfaceLink<&'rig DeviceLock>, OpenFailure> {
    Err(OpenFailure {
        message: "Windows has no PODxt Live route.".into(),
        cleanup_uncertain: false,
    })
}

#[cfg(any(test, target_os = "linux"))]
fn open_scoped<T>(
    verify: impl Fn() -> Result<(), String>,
    open: impl FnOnce(&mut dyn FnMut() -> Result<(), String>) -> Result<T, String>,
) -> Result<T, OpenFailure> {
    let mut cleanup_uncertain = false;
    let opened = open(&mut || {
        verify()?;
        cleanup_uncertain = true;
        Ok(())
    });
    opened.map_err(|message| OpenFailure {
        message,
        cleanup_uncertain,
    })
}

#[cfg(any(test, target_os = "macos"))]
fn open_exact_generation<T>(
    registry_id: Option<u64>,
    verify: impl Fn() -> Result<(), String>,
    open: impl FnOnce(u64, &dyn Fn() -> Result<(), String>) -> Result<T, String>,
) -> Result<T, OpenFailure> {
    let opened = (|| {
        verify()?;
        let registry_id =
            registry_id.ok_or("The verified Variax USB registry generation is unavailable.")?;
        open(registry_id, &verify)
    })();
    opened.map_err(|message| OpenFailure {
        cleanup_uncertain: message.contains(" Cleanup: "),
        message,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    #[derive(Clone, Copy)]
    enum Route {
        Scoped,
        ExactGeneration,
    }

    #[derive(Debug, Eq, PartialEq)]
    enum Event {
        Verify,
        Open,
        ClaimInterface1,
    }

    const CHANGED: &str = "The verified Variax attachment changed before interface 1 claim.";

    fn transcript(
        route: Route,
        registry_id: Option<u64>,
        valid_before_open: bool,
        valid_before_claim: bool,
        claim: Result<(), &'static str>,
    ) -> (Vec<Event>, Result<(), OpenFailure>) {
        let events = RefCell::new(Vec::new());
        let opened = Cell::new(false);
        let verify = || {
            events.borrow_mut().push(Event::Verify);
            let valid = if opened.get() {
                valid_before_claim
            } else {
                valid_before_open
            };
            if valid { Ok(()) } else { Err(CHANGED.into()) }
        };
        let open = |before_claim: &mut dyn FnMut() -> Result<(), String>| {
            events.borrow_mut().push(Event::Open);
            opened.set(true);
            before_claim()?;
            events.borrow_mut().push(Event::ClaimInterface1);
            claim.map_err(str::to_owned)
        };
        let result = match route {
            Route::Scoped => open_scoped(verify, open),
            Route::ExactGeneration => {
                open_exact_generation(registry_id, verify, |id, mut check| {
                    assert_eq!(id, 19);
                    open(&mut check)
                })
            }
        };
        (events.into_inner(), result)
    }

    #[test]
    fn paired_open_transcript_keeps_each_recheck_at_its_original_boundary() {
        use Event::*;
        for (route, expected) in [
            (Route::Scoped, &[Open, Verify, ClaimInterface1][..]),
            (
                Route::ExactGeneration,
                &[Verify, Open, Verify, ClaimInterface1][..],
            ),
        ] {
            let (events, result) = transcript(route, Some(19), true, true, Ok(()));
            assert_eq!(events, expected);
            result.unwrap();

            let (events, result) = transcript(route, Some(19), true, false, Ok(()));
            assert_eq!(events, expected[..expected.len() - 1]);
            let error = result.unwrap_err();
            assert_eq!(error.message, CHANGED);
            assert!(!error.cleanup_uncertain);
        }
        let (events, result) = transcript(Route::ExactGeneration, Some(19), false, true, Ok(()));
        assert_eq!(events, [Verify]);
        assert_eq!(result.unwrap_err().message, CHANGED);

        let (events, result) = transcript(Route::ExactGeneration, None, true, true, Ok(()));
        assert_eq!(events, [Verify]);
        let error = result.unwrap_err();
        assert_eq!(
            error.message,
            "The verified Variax USB registry generation is unavailable."
        );
        assert!(!error.cleanup_uncertain);
    }

    #[test]
    fn paired_claim_failure_preserves_error_text_and_route_cleanup_evidence() {
        use Event::*;
        for (route, expected) in [
            (Route::Scoped, &[Open, Verify, ClaimInterface1][..]),
            (
                Route::ExactGeneration,
                &[Verify, Open, Verify, ClaimInterface1][..],
            ),
        ] {
            for (message, failed_cleanup) in [
                ("Claim interface 1: Busy", false),
                ("Claim interface 1: Busy Cleanup: release failed", true),
            ] {
                let (events, result) = transcript(route, Some(19), true, true, Err(message));
                assert_eq!(events, expected);
                let error = result.unwrap_err();
                assert_eq!(error.message, message);
                assert_eq!(
                    error.cleanup_uncertain,
                    matches!(route, Route::Scoped) || failed_cleanup
                );
            }
        }
    }
}
