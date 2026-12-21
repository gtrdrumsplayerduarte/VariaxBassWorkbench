use std::io;
use std::os::fd::{IntoRawFd, OwnedFd};

#[allow(unsafe_code)]
pub(super) fn close_once(port: OwnedFd) -> io::Result<()> {
    let fd = port.into_raw_fd();
    // SAFETY: the owned descriptor was consumed. Linux releases its number
    // even on EINTR, so retrying could close an unrelated descriptor.
    if unsafe { libc::close(fd) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// ALSA's STATUS ioctl reports and clears bytes dropped by the input queue.
#[cfg(target_pointer_width = "64")]
#[allow(unsafe_code)]
pub(super) fn check_input_overruns(port: &std::fs::File) -> Result<(), String> {
    use std::os::fd::AsRawFd;

    // Linux UAPI sound/asound.h, struct snd_rawmidi_status (64-bit).
    #[repr(C)]
    struct Status {
        stream: libc::c_int,
        timestamp: libc::timespec,
        available: usize,
        overruns: usize,
        reserved: [u8; 16],
    }

    const STATUS: libc::Ioctl = libc::_IOWR::<Status>(b'W' as u32, 0x20);
    let mut status = Status {
        stream: 1, // SNDRV_RAWMIDI_STREAM_INPUT
        timestamp: libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        },
        available: 0,
        overruns: 0,
        reserved: [0; 16],
    };
    // SAFETY: the file owns the descriptor and status has the Linux UAPI
    // layout and storage for the full read/write argument.
    if unsafe { libc::ioctl(port.as_raw_fd(), STATUS, &raw mut status) } < 0 {
        return Err(format!(
            "Cannot check ALSA MIDI input loss: {}",
            io::Error::last_os_error()
        ));
    }
    if status.overruns > 0 {
        return Err(format!("ALSA MIDI input lost {} bytes.", status.overruns));
    }
    Ok(())
}

#[cfg(not(target_pointer_width = "64"))]
pub(super) fn check_input_overruns(_: &std::fs::File) -> Result<(), String> {
    Err("ALSA MIDI input loss checks are unavailable on this target.".into())
}

/// Configure time-stamped MIDI 1.0 input and suppress ALSA's optional
/// active-sensing output on close. Unsupported kernels fail before inquiry.
#[allow(unsafe_code)]
pub(super) fn configure_spider(port: &std::fs::File) -> io::Result<()> {
    use std::os::fd::AsRawFd;

    #[repr(C)]
    struct Params {
        stream: libc::c_int,
        buffer_size: usize,
        avail_min: usize,
        flags: libc::c_uint,
        mode: libc::c_uint,
        reserved: [u8; 12],
    }
    const KERNEL_VERSION: libc::Ioctl = libc::_IOR::<libc::c_int>(b'W' as u32, 0);
    const USER_VERSION: libc::Ioctl = libc::_IOW::<libc::c_int>(b'W' as u32, 2);
    const TIMESTAMP_VERSION: libc::c_int = 0x02_00_02;
    let mut version: libc::c_int = 0;
    let user_version = TIMESTAMP_VERSION;
    // SAFETY: the ALSA version ioctl writes one integer.
    if unsafe { libc::ioctl(port.as_raw_fd(), KERNEL_VERSION, &raw mut version) } < 0 {
        return Err(io::Error::last_os_error());
    }
    if version < TIMESTAMP_VERSION {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "ALSA raw MIDI lacks timestamp framing",
        ));
    }
    // SAFETY: the ALSA user-version ioctl reads one integer.
    if unsafe { libc::ioctl(port.as_raw_fd(), USER_VERSION, &raw const user_version) } < 0 {
        return Err(io::Error::last_os_error());
    }
    const PARAMS: libc::Ioctl = libc::_IOWR::<Params>(b'W' as u32, 0x10);
    const TIMESTAMP_MONOTONIC: libc::c_uint = 1 | (2 << 3);
    let mut params = Params {
        stream: 0,
        buffer_size: 4096,
        avail_min: 1,
        flags: 1, // no_active_sensing
        mode: 0,
        reserved: [0; 12],
    };
    // SAFETY: the file owns the ALSA descriptor and Params has the UAPI layout.
    if unsafe { libc::ioctl(port.as_raw_fd(), PARAMS, &raw mut params) } < 0 {
        return Err(io::Error::last_os_error());
    }
    params.stream = 1;
    params.avail_min = 32; // one complete timestamp record
    params.mode = TIMESTAMP_MONOTONIC;
    // SAFETY: same ABI as the output call above, on the input direction.
    if unsafe { libc::ioctl(port.as_raw_fd(), PARAMS, &raw mut params) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[allow(unsafe_code)]
pub(super) fn monotonic_time() -> io::Result<std::time::Duration> {
    let mut timestamp = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: timestamp is writable storage for the complete timespec.
    if unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &raw mut timestamp) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(std::time::Duration::new(
        timestamp.tv_sec as u64,
        timestamp.tv_nsec as u32,
    ))
}
