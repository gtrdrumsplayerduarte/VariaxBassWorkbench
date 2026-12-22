//! Narrow IOKit adapter. It only reads registry services, properties and
//! topology. No plug-in, user client or USB device/interface handle is opened.

#![deny(unsafe_op_in_unsafe_fn)]

/// The support-relevant positives in a scan, indexed by interface number.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PublishedInterfaces {
    IncompleteChildren {
        seen: [bool; 2],
    },
    Read {
        seen: [bool; 2],
        unknown_number: bool,
    },
}

#[cfg(any(test, all(target_os = "macos", not(feature = "test-support"))))]
fn read_interfaces(
    numbers: impl IntoIterator<Item = Option<u8>>,
    complete: impl FnOnce() -> bool,
) -> PublishedInterfaces {
    let mut seen = [false; 2];
    let mut unknown_number = false;
    for number in numbers {
        match number {
            Some(number @ 0..=1) => seen[usize::from(number)] = true,
            Some(_) => {}
            None => unknown_number = true,
        }
    }
    if complete() {
        PublishedInterfaces::Read {
            seen,
            unknown_number,
        }
    } else {
        PublishedInterfaces::IncompleteChildren { seen }
    }
}

#[cfg(target_os = "macos")]
/// Read-only metadata for a device service. Published interfaces are not a
/// claim or proof of availability to a client.
pub struct Record {
    pub product_id: u16,
    pub registry_id: u64,
    pub location_id: Option<u32>,
    pub address: Option<u8>,
    /// Absent registry property is distinct from an unsupported or malformed value.
    pub configuration: Option<u8>,
    pub ports: Vec<u8>,
    pub interfaces: PublishedInterfaces,
}
#[cfg(all(target_os = "macos", not(any(test, feature = "test-support"))))]
use std::ffi::{CStr, c_void};
#[cfg(all(target_os = "macos", not(any(test, feature = "test-support"))))]
use std::ptr;

#[cfg(all(target_os = "macos", not(any(test, feature = "test-support"))))]
type CfRef = *const c_void;

#[cfg(all(target_os = "macos", not(any(test, feature = "test-support"))))]
#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOServiceMatching(class: *const std::ffi::c_char) -> CfRef;
    fn IOServiceGetMatchingServices(port: u32, matching: CfRef, out: *mut u32) -> i32;
    fn IOIteratorNext(iterator: u32) -> u32;
    #[cfg(target_arch = "aarch64")]
    fn IOIteratorIsValid(iterator: u32) -> i32;
    #[cfg(target_arch = "x86_64")]
    fn IOIteratorIsValid(iterator: u32) -> u32;
    fn IOObjectRelease(object: u32) -> i32;
    fn IOObjectConformsTo(object: u32, class: *const std::ffi::c_char) -> u32;
    fn IORegistryEntryGetRegistryEntryID(entry: u32, out: *mut u64) -> i32;
    fn IORegistryEntryGetParentEntry(
        entry: u32,
        plane: *const std::ffi::c_char,
        out: *mut u32,
    ) -> i32;
    fn IORegistryEntryGetChildIterator(
        entry: u32,
        plane: *const std::ffi::c_char,
        out: *mut u32,
    ) -> i32;
    fn IORegistryEntryCreateCFProperty(
        entry: u32,
        key: CfRef,
        allocator: CfRef,
        options: u32,
    ) -> CfRef;
}

#[cfg(all(target_os = "macos", not(any(test, feature = "test-support"))))]
#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFStringCreateWithCString(
        allocator: CfRef,
        string: *const std::ffi::c_char,
        encoding: u32,
    ) -> CfRef;
    fn CFGetTypeID(value: CfRef) -> usize;
    fn CFNumberGetTypeID() -> usize;
    fn CFNumberGetValue(value: CfRef, number_type: isize, output: *mut i64) -> u8;
    fn CFDataGetTypeID() -> usize;
    fn CFDataGetLength(value: CfRef) -> isize;
    fn CFDataGetBytePtr(value: CfRef) -> *const u8;
    fn CFRelease(value: CfRef);
}

#[cfg(all(target_os = "macos", not(any(test, feature = "test-support"))))]
struct IoObject(u32);

#[cfg(all(target_os = "macos", not(any(test, feature = "test-support"))))]
impl IoObject {
    fn new(raw: u32) -> Option<Self> {
        (raw != 0).then(|| Self(raw))
    }

    fn next(&self) -> Option<Self> {
        // An iterator holds returned objects for the caller to release.
        Self::new(unsafe { IOIteratorNext(self.0) })
    }

    fn conforms(&self, class: &CStr) -> bool {
        // The held object and the C string remain valid for the call.
        unsafe { IOObjectConformsTo(self.0, class.as_ptr()) != 0 }
    }

    fn id(&self) -> Option<u64> {
        let mut id = 0;
        // The held service and writable output remain valid for the call.
        (unsafe { IORegistryEntryGetRegistryEntryID(self.0, &mut id) } == 0).then_some(id)
    }

    fn parent(&self, plane: &CStr) -> Option<Self> {
        let mut raw = 0;
        // The API returns a retained entry on success.
        let status = unsafe { IORegistryEntryGetParentEntry(self.0, plane.as_ptr(), &mut raw) };
        (status == 0).then(|| Self::new(raw)).flatten()
    }

    fn children(&self) -> Option<Self> {
        let mut raw = 0;
        // The API returns a retained iterator on success.
        let status =
            unsafe { IORegistryEntryGetChildIterator(self.0, c"IOService".as_ptr(), &mut raw) };
        (status == 0).then(|| Self::new(raw)).flatten()
    }

    fn property(&self, key: &CStr) -> Option<CfObject> {
        const UTF8: u32 = 0x0800_0100;
        // Both Create functions return owned CoreFoundation objects.
        let key =
            CfObject::new(unsafe { CFStringCreateWithCString(ptr::null(), key.as_ptr(), UTF8) })?;
        CfObject::new(unsafe { IORegistryEntryCreateCFProperty(self.0, key.0, ptr::null(), 0) })
    }

    fn number(&self, key: &CStr) -> Option<i64> {
        self.property(key)?.number()
    }

    fn configuration(&self) -> Option<u8> {
        self.property(c"kUSBCurrentConfiguration").map(|property| {
            property
                .number()
                .and_then(|value| value.try_into().ok())
                .unwrap_or(u8::MAX)
        })
    }

    fn port(&self) -> Option<u8> {
        self.number(c"PortNum")
            .and_then(|value| value.try_into().ok())
            .or_else(|| {
                // Match Darwin libusb's fallback to the IOService parent's port data.
                let property = self.parent(c"IOService")?.property(c"port")?;
                // The byte is valid while the checked CFData object is retained.
                unsafe {
                    if CFGetTypeID(property.0) != CFDataGetTypeID()
                        || CFDataGetLength(property.0) < 1
                    {
                        return None;
                    }
                    CFDataGetBytePtr(property.0).as_ref().copied()
                }
            })
            .filter(|port| *port != 0)
    }

    fn usb_parent(&self) -> Option<Self> {
        // The vendored get_device_parent_sessionID calls kIOUSBPlane.
        // IOService is used only for the separate parent port-data fallback.
        let mut next = self.parent(c"IOUSB");
        while let Some(parent) = next {
            if parent.number(c"sessionID").is_some() {
                return Some(parent);
            }
            next = parent.parent(c"IOUSB");
        }
        None
    }

    fn port_chain(&self) -> Option<Vec<u8>> {
        let mut ports = vec![self.port()?];
        let mut next = self.usb_parent();
        while let Some(parent) = next {
            next = parent.usb_parent();
            // A root hub without a port does not contribute to the chain.
            match parent.port() {
                Some(port) => ports.push(port),
                None if next.is_none() => break,
                None => return None,
            }
        }
        ports.reverse();
        Some(ports)
    }

    fn published_interfaces(&self) -> PublishedInterfaces {
        let Some(children) = self.children() else {
            return PublishedInterfaces::IncompleteChildren { seen: [false; 2] };
        };
        let numbers = std::iter::from_fn(|| children.next())
            .filter(|child| {
                child.conforms(c"IOUSBHostInterface") || child.conforms(c"IOUSBInterface")
            })
            .map(|child| {
                child
                    .number(c"bInterfaceNumber")
                    .and_then(|number| number.try_into().ok())
            });
        // A zero from IOIteratorNext can also mean the iterator became invalid.
        read_interfaces(numbers, || unsafe { IOIteratorIsValid(children.0) != 0 })
    }
}

#[cfg(all(target_os = "macos", not(any(test, feature = "test-support"))))]
impl CfObject {
    fn number(&self) -> Option<i64> {
        let mut result = 0;
        const SINT64: isize = 4;
        // Type check before using the number API, with a writable i64 result.
        (unsafe {
            CFGetTypeID(self.0) == CFNumberGetTypeID()
                && CFNumberGetValue(self.0, SINT64, &mut result) != 0
        })
        .then_some(result)
    }
}

#[cfg(all(target_os = "macos", not(any(test, feature = "test-support"))))]
impl Drop for IoObject {
    fn drop(&mut self) {
        // IoObject owns a single reference returned by IOKit.
        unsafe {
            IOObjectRelease(self.0);
        }
    }
}

#[cfg(all(target_os = "macos", not(any(test, feature = "test-support"))))]
struct CfObject(CfRef);

#[cfg(all(target_os = "macos", not(any(test, feature = "test-support"))))]
impl CfObject {
    fn new(raw: CfRef) -> Option<Self> {
        (!raw.is_null()).then(|| Self(raw))
    }
}

#[cfg(all(target_os = "macos", not(any(test, feature = "test-support"))))]
impl Drop for CfObject {
    fn drop(&mut self) {
        // CfObject owns a single reference from a Create function.
        unsafe {
            CFRelease(self.0);
        }
    }
}

#[cfg(all(target_os = "macos", any(test, feature = "test-support")))]
pub fn records(_: u16, _: u16) -> Result<Vec<Record>, String> {
    Err("Test builds disable native device access.".into())
}

#[cfg(all(target_os = "macos", not(any(test, feature = "test-support"))))]
pub fn records(vendor: u16, product: u16) -> Result<Vec<Record>, String> {
    retry_registry_query(|| read_records(vendor, Some(product)))
}

#[cfg(all(target_os = "macos", any(test, feature = "test-support")))]
pub fn vendor_records(_: u16) -> Result<Vec<Record>, String> {
    Err("Test builds disable native device access.".into())
}

#[cfg(all(target_os = "macos", not(any(test, feature = "test-support"))))]
pub fn vendor_records(vendor: u16) -> Result<Vec<Record>, String> {
    retry_registry_query(|| read_records(vendor, None))
}

#[cfg(any(test, all(target_os = "macos", not(feature = "test-support"))))]
fn retry_registry_query<T>(mut read: impl FnMut() -> Result<T, String>) -> Result<T, String> {
    read().or_else(|_| read())
}

#[cfg(all(target_os = "macos", not(any(test, feature = "test-support"))))]
fn read_records(vendor: u16, product: Option<u16>) -> Result<Vec<Record>, String> {
    let mut raw = 0;
    // IOServiceGetMatchingServices consumes the matching dictionary.
    let status = unsafe {
        let matching = IOServiceMatching(c"IOUSBHostDevice".as_ptr());
        if matching.is_null() {
            return Err("the USB device list from macOS (could not start the scan)".into());
        }
        IOServiceGetMatchingServices(0, matching, &mut raw)
    };
    let iterator = IoObject::new(raw).map(|iterator| std::iter::from_fn(move || iterator.next()));
    scan_matching_services(status, iterator, |device| {
        let product_id = u16::try_from(device.number(c"idProduct")?).ok()?;
        if device.number(c"idVendor") != Some(vendor.into())
            || product.is_some_and(|expected| expected != product_id)
        {
            return None;
        }
        Some(Record {
            product_id,
            registry_id: device.id()?,
            location_id: device.number(c"locationID").and_then(|value| {
                u32::try_from(value)
                    .ok()
                    .or_else(|| i32::try_from(value).ok().map(|signed| signed as u32))
            }),
            address: device
                .number(c"USB Address")
                .and_then(|value| u8::try_from(value).ok())
                .filter(|address| *address != 0),
            configuration: device.configuration(),
            ports: device.port_chain().unwrap_or_default(),
            interfaces: device.published_interfaces(),
        })
    })
}

#[cfg(any(test, all(target_os = "macos", not(feature = "test-support"))))]
fn scan_matching_services<Service, Entry>(
    status: i32,
    iterator: Option<impl Iterator<Item = Service>>,
    read: impl FnMut(Service) -> Option<Entry>,
) -> Result<Vec<Entry>, String> {
    if status != 0 {
        return Err(format!(
            "the USB device list from macOS (error {status:#x})"
        ));
    }
    // A successful query can have no iterator when no devices match.
    Ok(iterator.into_iter().flatten().filter_map(read).collect())
}

#[cfg(test)]
mod tests {
    use super::{
        PublishedInterfaces, read_interfaces, retry_registry_query, scan_matching_services,
    };
    use std::cell::Cell;

    #[derive(Default)]
    struct Calls {
        next: Cell<u32>,
        release: Cell<u32>,
    }

    struct EmptyIterator<'a>(&'a Calls);

    impl Iterator for EmptyIterator<'_> {
        type Item = ();

        fn next(&mut self) -> Option<Self::Item> {
            self.0.next.set(self.0.next.get() + 1);
            None
        }
    }

    impl Drop for EmptyIterator<'_> {
        fn drop(&mut self) {
            self.0.release.set(self.0.release.get() + 1);
        }
    }

    fn unexpected_service((): ()) -> Option<()> {
        panic!("an empty or failed scan must never read a service")
    }

    #[test]
    fn interface_evidence_distinguishes_invalidation_and_unreadable_numbers() {
        assert_eq!(
            read_interfaces([Some(0), None, Some(2), Some(0)], || true),
            PublishedInterfaces::Read {
                seen: [true, false],
                unknown_number: true
            },
        );
        assert_eq!(
            read_interfaces([Some(1)], || false),
            PublishedInterfaces::IncompleteChildren {
                seen: [false, true]
            },
        );
        assert_eq!(
            read_interfaces([], || true),
            PublishedInterfaces::Read {
                seen: [false; 2],
                unknown_number: false
            },
        );
    }

    #[test]
    fn success_without_an_iterator_is_an_empty_scan_and_needs_no_retry() {
        let mut calls = 0;
        let records = retry_registry_query(|| {
            calls += 1;
            scan_matching_services(0, None::<EmptyIterator<'_>>, unexpected_service)
        });
        assert_eq!(records, Ok(vec![]));
        assert_eq!(calls, 1);
    }

    #[test]
    fn a_registry_failure_retries_once_and_can_recover_to_an_empty_scan() {
        let status = 0xe000_02bdu32 as i32;
        for second_status in [0, status] {
            let mut attempts = [status, second_status].into_iter();
            let records = retry_registry_query(|| {
                scan_matching_services(
                    attempts.next().unwrap(),
                    None::<EmptyIterator<'_>>,
                    unexpected_service,
                )
            });
            assert_eq!(attempts.next(), None);
            if second_status == 0 {
                assert_eq!(records, Ok(vec![]));
            } else {
                assert_eq!(
                    records,
                    Err("the USB device list from macOS (error 0xe00002bd)".into())
                );
            }
        }
    }

    #[test]
    fn scan_with_no_matching_services_returns_an_empty_list() {
        let records: Vec<()> =
            scan_matching_services(0, Some([1, 2].into_iter()), |_| None).unwrap();
        assert!(records.is_empty());
    }

    #[test]
    fn nonzero_status_remains_the_error_with_or_without_an_iterator() {
        let calls = Calls::default();
        let status = 0xe000_02bdu32 as i32;
        for iterator in [None, Some(EmptyIterator(&calls))] {
            assert_eq!(
                scan_matching_services(status, iterator, unexpected_service),
                Err("the USB device list from macOS (error 0xe00002bd)".into())
            );
        }
        assert_eq!(calls.next.get(), 0);
        assert_eq!(calls.release.get(), 1);
    }

    #[test]
    fn valid_empty_scan_iterates_and_releases_normally() {
        let calls = Calls::default();
        let records =
            scan_matching_services(0, Some(EmptyIterator(&calls)), unexpected_service).unwrap();
        assert!(records.is_empty());
        assert_eq!(calls.next.get(), 1);
        assert_eq!(calls.release.get(), 1);
    }
}

#[cfg(all(target_os = "macos", not(any(test, feature = "test-support"))))]
pub mod notifications;
