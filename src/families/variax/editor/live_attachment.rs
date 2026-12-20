use crate::editor::{detection::DeviceKey, tabs::DeviceTab};

#[derive(Clone)]
pub(super) struct Attachment {
    pub(super) key: DeviceKey,
    pub(super) path: String,
    pub(super) address: u8,
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows", test))]
    pub(super) held: Option<std::sync::Arc<super::held::Held>>,
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows", test))]
    pub(super) command_trace: Option<super::diagnostics::Operation>,
    #[cfg(any(test, target_os = "linux", target_os = "macos", target_os = "windows"))]
    pub(super) companion:
        Option<std::sync::Arc<crate::editor::detection::variax_companion::Dispatch>>,
}

impl Attachment {
    pub(super) fn diagnostic_route(&self) -> variax_workbench::session_log::ConnectionRoute {
        self.route_class().into()
    }

    pub(super) fn route_class(&self) -> line6_devices::session::RouteClass {
        use line6_devices::session::RouteClass;

        if self.key.attachment.standalone_variax {
            return if self.key.attachment.usb_registry_id().is_some() {
                RouteClass::MacVariaxUsbInterface
            } else {
                RouteClass::LinuxVariaxUsbInterface
            };
        }
        if self.key.attachment.usb_registry_id().is_some() {
            RouteClass::MacVariaxViaPodxtUsb
        } else if cfg!(target_os = "linux") {
            RouteClass::LinuxVariaxViaPodxtUsb
        } else {
            RouteClass::Unspecified
        }
    }

    pub(super) fn current_for_companion(&self) -> bool {
        #[cfg(any(test, target_os = "linux", target_os = "macos", target_os = "windows"))]
        if let Some(companion) = &self.companion {
            return companion.is_current(&self.key);
        }
        true
    }

    #[cfg(any(test, target_os = "linux", target_os = "macos", target_os = "windows"))]
    pub(super) fn direct_fallback_safe(&self) -> bool {
        self.companion
            .as_ref()
            .is_none_or(|companion| companion.direct_fallback_safe(&self.key))
    }

    #[cfg(all(
        not(test),
        any(target_os = "linux", target_os = "macos", target_os = "windows")
    ))]
    pub(super) fn open_checked<'rig>(
        &self,
        rig: &'rig line6_devices::device_lock::DeviceLock,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<
        line6_devices::transport::usb::UsbInterfaceLink<
            &'rig line6_devices::device_lock::DeviceLock,
        >,
        OpenFailure,
    > {
        self.open_checked_with_route(rig, cancelled, false)
    }

    #[cfg(all(
        not(test),
        any(target_os = "linux", target_os = "macos", target_os = "windows")
    ))]
    pub(super) fn open_direct_checked<'rig>(
        &self,
        rig: &'rig line6_devices::device_lock::DeviceLock,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<
        line6_devices::transport::usb::UsbInterfaceLink<
            &'rig line6_devices::device_lock::DeviceLock,
        >,
        OpenFailure,
    > {
        self.open_checked_with_route(rig, cancelled, true)
    }

    #[cfg(all(
        not(test),
        any(target_os = "linux", target_os = "macos", target_os = "windows")
    ))]
    fn open_checked_with_route<'rig>(
        &self,
        rig: &'rig line6_devices::device_lock::DeviceLock,
        cancelled: &dyn Fn() -> bool,
        direct: bool,
    ) -> Result<
        line6_devices::transport::usb::UsbInterfaceLink<
            &'rig line6_devices::device_lock::DeviceLock,
        >,
        OpenFailure,
    > {
        use line6_devices::transport::usb::variax_editor;
        use variax_workbench::hardware_gates::{Gate, run_if_unlocked};

        if self.key.attachment.standalone_variax {
            return variax_workbench::usb::check_variax_interface(
                rig,
                (&self.path, self.address),
                self.key.attachment.usb_registry_id(),
                cancelled,
            )
            .map_err(|message| OpenFailure {
                cleanup_uncertain: message.contains(" Cleanup: "),
                message,
            });
        }
        run_if_unlocked(Gate::OsDiscovery, || {
            run_if_unlocked(Gate::IdentityRequest, || {
                Ok(variax_editor::open_checked(
                    rig,
                    &self.path,
                    self.address,
                    self.key.attachment.usb_registry_id(),
                    || {
                        if cancelled()
                            || !self.current_for_companion()
                            || (direct && !self.direct_fallback_safe())
                        {
                            return Err(
                                "The verified Variax attachment changed before interface 1 claim."
                                    .into(),
                            );
                        }
                        Ok(())
                    },
                ))
            })
        })
        .map_err(|message| OpenFailure {
            message,
            cleanup_uncertain: false,
        })?
    }

    pub(super) fn verified(device: &DeviceTab) -> Option<Self> {
        let (path, address) = device.verified_attachment()?;
        Some(Self {
            key: device.device.key.clone(),
            path: path.into(),
            address,
            #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows", test))]
            held: None,
            #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows", test))]
            command_trace: None,
            #[cfg(any(test, target_os = "linux", target_os = "macos", target_os = "windows"))]
            companion: device.device.variax_companion.clone(),
        })
    }
}

impl PartialEq for Attachment {
    fn eq(&self, other: &Self) -> bool {
        if self.key != other.key {
            return false;
        }
        #[cfg(any(test, target_os = "linux", target_os = "macos", target_os = "windows"))]
        if self.key.attachment.usb_registry_id().is_some() {
            return self.companion.is_some() == other.companion.is_some();
        }
        true
    }
}

impl Eq for Attachment {}

#[cfg(all(
    not(test),
    any(target_os = "linux", target_os = "macos", target_os = "windows")
))]
pub(super) use line6_devices::transport::usb::variax_editor::OpenFailure;
