use super::*;

fn parse(packet: &[u8]) -> Option<PhysicalUsbEvent> {
    let mut fields = packet.split(|byte| *byte == 0);
    let header = std::str::from_utf8(fields.next()?).ok()?;
    let (action, path) = header.split_once('@')?;
    let change = match action {
        "add" => Change::Added,
        "remove" => Change::Removed,
        _ => return None,
    };
    let mut usb = false;
    let mut device = false;
    let mut vendor = None;
    let mut address = None;
    for field in fields {
        match field {
            b"SUBSYSTEM=usb" => usb = true,
            b"DEVTYPE=usb_device" => device = true,
            product if product.starts_with(b"PRODUCT=") => {
                let product = std::str::from_utf8(&product[8..]).ok()?;
                vendor = u16::from_str_radix(product.split('/').next()?, 16).ok();
            }
            address_field if address_field.starts_with(b"DEVNUM=") => {
                address = std::str::from_utf8(&address_field[7..])
                    .ok()
                    .and_then(|value| value.parse().ok());
            }
            _ => {}
        }
    }
    // The final DEVPATH component is the name in /sys/bus/usb/devices.
    let (_, name) = path.rsplit_once('/')?;
    (usb && device && vendor == Some(LINE6_VENDOR) && path.starts_with("/devices/")).then(|| {
        PhysicalUsbEvent {
            change,
            attachment: Attachment::LinuxDevice {
                path: name.into(),
                address,
            },
        }
    })
}

pub(super) struct Source<F>(pub F);

impl<F: FnMut(&mut [u8]) -> io::Result<Option<usize>>> EventSource for Source<F> {
    fn next_event(&mut self) -> io::Result<Option<PhysicalUsbEvent>> {
        let mut buffer = [0; 8192];
        while let Some(n) = (self.0)(&mut buffer)? {
            if n < buffer.len()
                && let Some(event) = parse(&buffer[..n])
            {
                return Ok(Some(event));
            }
        }
        Ok(None)
    }
}

#[cfg(all(target_os = "linux", not(test), not(feature = "test-support")))]
#[allow(unsafe_code)]
pub(super) fn subscribe() -> io::Result<Monitor> {
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    // SAFETY: A successful socket call gives this function ownership of a descriptor.
    let raw = unsafe {
        libc::socket(
            libc::AF_NETLINK,
            libc::SOCK_DGRAM | libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC,
            libc::NETLINK_KOBJECT_UEVENT,
        )
    };
    if raw < 0 {
        return Err(io::Error::last_os_error());
    }
    let socket = unsafe { OwnedFd::from_raw_fd(raw) };
    // Listen to the kernel multicast group, without a libudev dependency.
    let mut address: libc::sockaddr_nl = unsafe { std::mem::zeroed() };
    address.nl_family = libc::AF_NETLINK as libc::sa_family_t;
    address.nl_groups = 1;
    let size = std::mem::size_of_val(&address) as libc::socklen_t;
    // SAFETY: address is a complete netlink socket address.
    if unsafe { libc::bind(raw, std::ptr::from_ref(&address).cast(), size) } < 0 {
        return Err(io::Error::last_os_error());
    }
    let receive = move |buffer: &mut [u8]| {
        loop {
            let mut sender: libc::sockaddr_nl = unsafe { std::mem::zeroed() };
            let mut sender_size = size;
            // SAFETY: The buffer and sender address remain writable for the call.
            let n = unsafe {
                libc::recvfrom(
                    socket.as_raw_fd(),
                    buffer.as_mut_ptr().cast(),
                    buffer.len(),
                    libc::MSG_TRUNC,
                    std::ptr::from_mut(&mut sender).cast(),
                    &mut sender_size,
                )
            };
            if n >= 0 {
                if sender_size == size && sender.nl_pid == 0 && sender.nl_groups == 1 {
                    return Ok(Some(n as usize));
                }
                continue;
            }
            let error = io::Error::last_os_error();
            match error.kind() {
                io::ErrorKind::WouldBlock => return Ok(None),
                io::ErrorKind::Interrupted => continue,
                _ => return Err(error),
            }
        }
    };
    Ok(Monitor {
        source: Box::new(Source(receive)),
    })
}
