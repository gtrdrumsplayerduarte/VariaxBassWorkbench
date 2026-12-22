use super::*;

pub(super) fn interface_event(change: Change, link: &[u16]) -> Option<PhysicalUsbEvent> {
    let end = link.iter().position(|unit| *unit == 0)?;
    let link = String::from_utf16(&link[..end]).ok()?.to_ascii_lowercase();
    let ids = link.strip_prefix(r"\\?\usb#")?.split('#').next()?;
    let (vendor, product) = ids.split_once("&pid_")?;
    if u16::from_str_radix(vendor.strip_prefix("vid_")?, 16).ok()? != LINE6_VENDOR
        || product.len() != 4
        || u16::from_str_radix(product, 16).is_err()
    {
        return None;
    }
    Some(PhysicalUsbEvent {
        change,
        attachment: Attachment::WindowsInterface(link),
    })
}

#[cfg(all(windows, not(test), not(feature = "test-support")))]
#[allow(unsafe_code)]
mod native {
    use super::*;
    use std::ffi::c_void;
    use std::mem::{offset_of, size_of};
    use std::ptr;
    use std::sync::mpsc;
    use windows_sys::Win32::Devices::DeviceAndDriverInstallation::*;
    use windows_sys::core::GUID;

    const USB_DEVICE_INTERFACE: GUID = GUID::from_u128(0xa5dcbf10_6530_11d2_901f_00c04fb951ed);
    type Sender = mpsc::Sender<PhysicalUsbEvent>;

    struct Subscription {
        handle: HCMNOTIFICATION,
        sender: Option<Box<Sender>>,
    }

    impl Drop for Subscription {
        fn drop(&mut self) {
            // SAFETY: This owned registration is released outside its callback.
            if unsafe { CM_Unregister_Notification(self.handle) } != CR_SUCCESS
                && let Some(sender) = self.sender.take()
            {
                // The OS may still call back if it did not confirm release.
                let _ = Box::into_raw(sender);
            }
        }
    }

    struct Source<S> {
        _subscription: Subscription,
        queue: S,
    }

    impl<S: EventSource> EventSource for Source<S> {
        fn next_event(&mut self) -> io::Result<Option<PhysicalUsbEvent>> {
            self.queue.next_event()
        }
    }

    pub(in super::super) fn subscribe() -> io::Result<Monitor> {
        let (sender, queue) = native_queue(|event| event);
        let sender = Box::new(sender);
        let filter = CM_NOTIFY_FILTER {
            cbSize: size_of::<CM_NOTIFY_FILTER>() as u32,
            FilterType: CM_NOTIFY_FILTER_TYPE_DEVICEINTERFACE,
            u: CM_NOTIFY_FILTER_0 {
                DeviceInterface: CM_NOTIFY_FILTER_0_0 {
                    ClassGuid: USB_DEVICE_INTERFACE,
                },
            },
            ..Default::default()
        };
        let mut handle = ptr::null_mut();
        // SAFETY: The filter and output are initialized. The callback context
        // remains stable until Windows confirms that registration has ended.
        let status = unsafe {
            CM_Register_Notification(
                &filter,
                ptr::from_ref(sender.as_ref()).cast(),
                Some(changed),
                &mut handle,
            )
        };
        if handle.is_null() {
            return Err(io::Error::other(format!(
                "CM_Register_Notification: {status:#x}"
            )));
        }
        let subscription = Subscription {
            handle,
            sender: Some(sender),
        };
        if status != CR_SUCCESS {
            return Err(io::Error::other(format!(
                "CM_Register_Notification: {status:#x}"
            )));
        }
        Ok(Monitor {
            source: Box::new(Source {
                _subscription: subscription,
                queue,
            }),
        })
    }

    unsafe extern "system" fn changed(
        _: HCMNOTIFICATION,
        context: *const c_void,
        action: CM_NOTIFY_ACTION,
        data: *const CM_NOTIFY_EVENT_DATA,
        size: u32,
    ) -> u32 {
        let change = match action {
            CM_NOTIFY_ACTION_DEVICEINTERFACEARRIVAL => Change::Added,
            CM_NOTIFY_ACTION_DEVICEINTERFACEREMOVAL => Change::Removed,
            _ => return 0,
        };
        const OFFSET: usize = offset_of!(CM_NOTIFY_EVENT_DATA, u)
            + offset_of!(CM_NOTIFY_EVENT_DATA_0_0, SymbolicLink);
        let size = size as usize;
        if data.is_null() || size < OFFSET + size_of::<u16>() {
            return 0;
        }
        // SAFETY: This registration only receives interface data. The callback
        // supplies the byte length of the variable-size record.
        let link = unsafe {
            std::slice::from_raw_parts(
                data.cast::<u8>().add(OFFSET).cast::<u16>(),
                (size - OFFSET) / size_of::<u16>(),
            )
        };
        if let Some(event) = interface_event(change, link) {
            // SAFETY: The subscription retains the sender through callback completion.
            let _ = unsafe { &*context.cast::<Sender>() }.send(event);
        }
        0
    }
}
#[cfg(all(windows, not(test), not(feature = "test-support")))]
pub(super) use native::subscribe;
