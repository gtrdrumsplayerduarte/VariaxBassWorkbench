//! Passive Windows USB device-instance metadata. No handles are opened.
#![allow(unsafe_code)]

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsbObservation {
    pub instance: String,
    pub product: u16,
}

pub(super) fn classify_instance(instance: &str) -> Option<UsbObservation> {
    let upper = instance.to_ascii_uppercase();
    let rest = upper.strip_prefix("USB\\VID_0E41&PID_")?;
    let product = u16::from_str_radix(rest.get(..4)?, 16).ok()?;
    let suffix = rest.get(4..)?;
    if !suffix.starts_with('\\') {
        return None;
    }
    Some(UsbObservation {
        instance: instance.to_owned(),
        product,
    })
}

#[cfg(all(target_os = "windows", not(any(test, feature = "test-support"))))]
pub fn inventory() -> Result<Vec<UsbObservation>, String> {
    use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
        CM_GETIDLIST_FILTER_ENUMERATOR, CM_GETIDLIST_FILTER_PRESENT, CM_Get_Device_ID_List_SizeW,
        CM_Get_Device_ID_ListW, CR_SUCCESS,
    };
    const MAX_UNITS: u32 = 128 * 1024;
    let filter: Vec<u16> = "USB".encode_utf16().chain([0]).collect();
    let flags = CM_GETIDLIST_FILTER_ENUMERATOR | CM_GETIDLIST_FILTER_PRESENT;
    let mut length = 0;
    // SAFETY: The enumerator is terminated and length is writable.
    let result = unsafe { CM_Get_Device_ID_List_SizeW(&mut length, filter.as_ptr(), flags) };
    if result != CR_SUCCESS || !(1..=MAX_UNITS).contains(&length) {
        return Err(format!(
            "Could not size the USB device inventory ({result:#x})."
        ));
    }
    let mut buffer = vec![0u16; length as usize];
    // SAFETY: The buffer holds length UTF-16 units and the filter is terminated.
    let result =
        unsafe { CM_Get_Device_ID_ListW(filter.as_ptr(), buffer.as_mut_ptr(), length, flags) };
    if result != CR_SUCCESS {
        return Err(format!(
            "Could not read the USB device inventory ({result:#x})."
        ));
    }
    parse_inventory(&buffer)
}

#[cfg(all(target_os = "windows", any(test, feature = "test-support")))]
pub fn inventory() -> Result<Vec<UsbObservation>, String> {
    Err(super::TEST_DEVICE_REFUSAL.into())
}

#[cfg(any(test, all(target_os = "windows", not(feature = "test-support"))))]
fn parse_inventory(buffer: &[u16]) -> Result<Vec<UsbObservation>, String> {
    if buffer != [0] && !buffer.ends_with(&[0, 0]) {
        return Err("Incomplete USB device inventory.".into());
    }
    let mut devices = Vec::new();
    for part in buffer
        .split(|unit| *unit == 0)
        .take_while(|part| !part.is_empty())
    {
        let name = String::from_utf16(part).map_err(|_| "Invalid USB instance ID.")?;
        if let Some(device) = classify_instance(&name) {
            devices.push(device);
        }
    }
    Ok(devices)
}

#[cfg(test)]
#[test]
fn fixture_enumeration_filters_non_line6_and_composite_interfaces() {
    let rows = [
        "USB\\VID_0E41&PID_4650\\A",
        "usb\\vid_0e41&pid_4152\\B",
        "USB\\VID_1234&PID_4650\\C",
        "USB\\VID_0E41&PID_4650&MI_01\\D",
    ];
    let buffer: Vec<_> = rows
        .iter()
        .flat_map(|s| s.encode_utf16().chain([0]))
        .chain([0])
        .collect();
    let devices = parse_inventory(&buffer).unwrap();
    assert_eq!(
        devices.iter().map(|d| d.product).collect::<Vec<_>>(),
        [0x4650, 0x4152]
    );
    assert!(parse_inventory(&buffer[..buffer.len() - 1]).is_err());
    assert!(parse_inventory(&[0]).unwrap().is_empty());
}
