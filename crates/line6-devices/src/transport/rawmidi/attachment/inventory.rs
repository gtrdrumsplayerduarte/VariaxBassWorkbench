//! Kernel metadata that relates a USB attachment to one ALSA raw MIDI node.

use crate::family::spider_v::Member;

#[cfg(any(test, not(feature = "test-support")))]
use crate::family::podxt::transport::PODXT_LIVE_MIDI;
#[cfg(any(test, not(feature = "test-support")))]
use std::{fs, path::Path};
use std::{
    fs::Metadata,
    io,
    os::unix::fs::{FileTypeExt, MetadataExt},
    path::PathBuf,
};

#[cfg(any(test, not(feature = "test-support")))]
const PODXT_LIVE: (u16, u16) = (0x0e41, 0x4650);

#[derive(Debug, PartialEq, Eq)]
pub(super) struct AttachmentIdentity {
    pub(super) device: PathBuf,
    pub(super) node: NodeIdentity,
    pub(super) usb: Inode,
    pub(super) interface: Inode,
    pub(super) card: Inode,
    pub(super) midi: Inode,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Inode(pub(super) u64, pub(super) u64);

impl Inode {
    fn from_metadata(metadata: &Metadata) -> Self {
        Self(metadata.dev(), metadata.ino())
    }

    #[cfg(any(test, not(feature = "test-support")))]
    fn read(path: &Path) -> Result<Self, String> {
        metadata(path).map(|metadata| Self::from_metadata(&metadata))
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct NodeIdentity {
    pub(super) inode: Inode,
    pub(super) rdev: u64,
}

impl NodeIdentity {
    pub(super) fn from_metadata(metadata: &Metadata) -> io::Result<Self> {
        if !metadata.file_type().is_char_device() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "expected a character device",
            ));
        }
        Ok(Self {
            inode: Inode::from_metadata(metadata),
            rdev: metadata.rdev(),
        })
    }
}

#[cfg(any(test, feature = "test-support"))]
pub(super) fn probe(_: &str, _: u8) -> Result<AttachmentIdentity, String> {
    Err(crate::transport::TEST_DEVICE_REFUSAL.into())
}

#[cfg(not(any(test, feature = "test-support")))]
pub(super) fn probe(usb_path: &str, address: u8) -> Result<AttachmentIdentity, String> {
    probe_with(Path::new("/sys"), usb_path, address, |node| {
        NodeIdentity::from_metadata(&fs::symlink_metadata(node)?)
    })
}

#[cfg(any(test, not(feature = "test-support")))]
pub(super) fn probe_with(
    sys: &Path,
    usb_path: &str,
    address: u8,
    node_identity: impl FnOnce(&Path) -> io::Result<NodeIdentity>,
) -> Result<AttachmentIdentity, String> {
    // Match discovery's Linux bus/port and enumeration-address policy.
    let port_number = |part: &str| part.parse::<u8>().is_ok_and(|n| n != 0);
    if !(1..=127).contains(&address)
        || !usb_path
            .split_once('-')
            .is_some_and(|(bus, ports)| port_number(bus) && ports.split('.').all(port_number))
    {
        return Err("invalid PODxt Live USB selection".into());
    }

    let usb_devices = sys.join("bus/usb/devices");
    let usb = unique_podxt(&usb_devices, PODXT_LIVE)?;
    let usb = canonical(&usb)?;
    let usb_inode = Inode::read(&usb)?;
    if usb.file_name().and_then(|name| name.to_str()) != Some(usb_path)
        || read_attr(&usb, "devnum")?.parse::<u8>().ok() != Some(address)
    {
        return Err(format!(
            "selected PODxt Live USB {usb_path} address {address} changed"
        ));
    }

    let interface = canonical(&usb_devices.join(format!("{usb_path}:1.0")))?;
    let driver = interface.join("driver");
    let driver_name =
        fs::read_link(&driver).map_err(|error| format!("{}: {error}", driver.display()))?;
    if interface.parent() != Some(&usb)
        || !matches!(
            driver_name.file_name().and_then(|name| name.to_str()),
            Some("snd-usb-pod" | "snd_usb_pod")
        )
    {
        return Err("selected PODxt Live has no expected interface 0 driver".into());
    }

    let sound = sys.join("class/sound");
    let card_index = unique_card(&sound)?;
    let card = canonical(&sound.join(format!("card{card_index}")))?;
    let device = PODXT_LIVE_MIDI.device_node(card_index);
    let midi = canonical(&sound.join(device.file_name().expect("MIDI node basename")))?;
    if !card.starts_with(&interface)
        || read_attr(&card, "id")? != PODXT_LIVE_MIDI.card_id
        || midi.parent() != Some(&card)
    {
        return Err("the ALSA MIDI node is not beneath the selected PODxt Live interface 0".into());
    }
    let dev = read_attr(&midi, "dev")?;
    let expected = dev
        .split_once(':')
        .and_then(|(major, minor)| Some(libc::makedev(major.parse().ok()?, minor.parse().ok()?)))
        .ok_or_else(|| format!("{} has an invalid device number: {dev}", midi.display()))?;
    let node = node_identity(&device).map_err(|error| format!("{}: {error}", device.display()))?;
    if node.rdev != expected {
        return Err(format!(
            "{} does not have the ALSA MIDI device number {dev}",
            device.display()
        ));
    }

    let identity = AttachmentIdentity {
        device,
        node,
        usb: usb_inode,
        interface: Inode::read(&interface)?,
        card: Inode::read(&card)?,
        midi: Inode::read(&midi)?,
    };
    if Inode::read(&usb)? != identity.usb {
        return Err("PODxt Live USB attachment changed while reading its MIDI node".into());
    }
    Ok(identity)
}

#[cfg(any(test, not(feature = "test-support")))]
pub(super) fn unique_podxt(devices: &Path, expected: (u16, u16)) -> Result<PathBuf, String> {
    unique_usb(devices, expected, "PODxt Live")
}

#[cfg(any(test, not(feature = "test-support")))]
fn unique_usb(devices: &Path, expected: (u16, u16), model: &str) -> Result<PathBuf, String> {
    let mut found = None;
    for entry in entries(devices)? {
        let entry = entry.map_err(|error| format!("{}: {error}", devices.display()))?;
        if entry.file_name().as_encoded_bytes().contains(&b':') {
            continue;
        }
        let device = entry.path();
        let ids = [
            read_attr(&device, "idVendor")?,
            read_attr(&device, "idProduct")?,
        ];
        let [vendor, product] = ids.map(|id| u16::from_str_radix(&id, 16).ok());
        match (vendor, product) {
            (Some(vendor), Some(product)) if (vendor, product) == expected => {
                if found.replace(device).is_some() {
                    return Err(format!("multiple {model} USB attachments"));
                }
            }
            (Some(_), Some(_)) => {}
            _ => return Err(format!("{} has an invalid USB identity", device.display())),
        }
    }
    found.ok_or_else(|| format!("no {model} USB attachment"))
}

#[cfg(any(test, not(feature = "test-support")))]
fn unique_card(sound: &Path) -> Result<u32, String> {
    let mut found = None;
    for entry in entries(sound)? {
        let entry = entry.map_err(|error| format!("{}: {error}", sound.display()))?;
        let name = entry.file_name();
        let Some(index) = name
            .to_str()
            .and_then(|name| name.strip_prefix("card"))
            .and_then(|index| index.parse().ok())
        else {
            continue;
        };
        if read_attr(&entry.path(), "id")? == PODXT_LIVE_MIDI.card_id
            && found.replace(index).is_some()
        {
            return Err("multiple PODxt Live ALSA MIDI cards".into());
        }
    }
    found.ok_or_else(|| "no PODxt Live ALSA MIDI card".into())
}

#[cfg(any(test, not(feature = "test-support")))]
fn read_attr(path: &Path, name: &str) -> Result<String, String> {
    let path = path.join(name);
    fs::read_to_string(&path)
        .map(|text| text.trim().to_owned())
        .map_err(|error| format!("{}: {error}", path.display()))
}

#[cfg(any(test, not(feature = "test-support")))]
fn entries(path: &Path) -> Result<fs::ReadDir, String> {
    fs::read_dir(path).map_err(|error| format!("{}: {error}", path.display()))
}

#[cfg(any(test, not(feature = "test-support")))]
fn metadata(path: &Path) -> Result<Metadata, String> {
    fs::metadata(path).map_err(|error| format!("{}: {error}", path.display()))
}

#[cfg(any(test, not(feature = "test-support")))]
fn canonical(path: &Path) -> Result<PathBuf, String> {
    fs::canonicalize(path).map_err(|error| format!("{}: {error}", path.display()))
}

#[cfg(any(test, feature = "test-support"))]
pub(super) fn probe_spider(_member: Member) -> Result<(String, u8, AttachmentIdentity), String> {
    Err(crate::transport::TEST_DEVICE_REFUSAL.into())
}

#[cfg(not(any(test, feature = "test-support")))]
pub(super) fn probe_spider(member: Member) -> Result<(String, u8, AttachmentIdentity), String> {
    probe_spider_with(Path::new("/sys"), member, |node| {
        NodeIdentity::from_metadata(&fs::symlink_metadata(node)?)
    })
}

#[cfg(any(test, not(feature = "test-support")))]
pub(super) fn probe_spider_with(
    sys: &Path,
    member: Member,
    node_identity: impl FnOnce(&Path) -> io::Result<NodeIdentity>,
) -> Result<(String, u8, AttachmentIdentity), String> {
    let model = member.name();

    let devices = sys.join("bus/usb/devices");
    let usb = canonical(&unique_usb(&devices, member.usb_id(), model)?)?;
    let usb_inode = Inode::read(&usb)?;
    let name = usb
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| format!("{model} has no USB topology name"))?
        .to_owned();
    let address = read_attr(&usb, "devnum")?
        .parse::<u8>()
        .ok()
        .filter(|number| (1..=127).contains(number))
        .ok_or_else(|| format!("{model} has no valid USB address"))?;
    let config = read_attr(&usb, "bConfigurationValue")?
        .parse::<u8>()
        .map_err(|_| format!("{model} has no valid USB configuration"))?;
    let interface = if member == Member::V30 {
        let interface = canonical(&devices.join(format!("{name}:{config}.1")))?;
        if interface.parent() != Some(&usb) || !standard_midi_interface(&interface)? {
            return Err(format!(
                "{model} interface 1 has no standard USB MIDI driver"
            ));
        }
        interface
    } else {
        let prefix = format!("{name}:{config}.");
        let mut interface = None;
        for entry in entries(&usb)? {
            let entry = entry.map_err(|error| format!("{model} USB interface: {error}"))?;
            if !entry.file_name().to_string_lossy().starts_with(&prefix) {
                continue;
            }
            let candidate = canonical(&entry.path())?;
            if candidate.parent() == Some(&usb)
                && standard_midi_interface(&candidate)?
                && interface.replace(candidate).is_some()
            {
                return Err(format!("{model} exposes several USB MIDI interfaces"));
            }
        }
        interface.ok_or_else(|| format!("{model} has no standard USB MIDI interface"))?
    };

    // ALSA can place its card below the audio-control interface. Match the
    // raw MIDI node to the physical USB device, independently of that layout.
    let sound = sys.join("class/sound");
    let mut selected = None;
    for entry in entries(&sound)? {
        let entry = entry.map_err(|error| format!("ALSA MIDI enumeration: {error}"))?;
        let name = entry.file_name();
        let Some((card_index, device_index)) = name
            .to_str()
            .and_then(|name| name.strip_prefix("midiC"))
            .and_then(|name| name.split_once('D'))
            .and_then(|(card, device)| {
                Some((card.parse::<u32>().ok()?, device.parse::<u32>().ok()?))
            })
        else {
            continue;
        };
        let midi = canonical(&entry.path())?;
        if !midi.starts_with(&usb) {
            continue;
        }
        let card = canonical(&sound.join(format!("card{card_index}")))?;
        if midi.parent() != Some(&card) {
            return Err(format!("{model} ALSA MIDI node changed during discovery"));
        }
        let device = PathBuf::from(format!("/dev/snd/midiC{card_index}D{device_index}"));
        if selected.replace((device, midi, card)).is_some() {
            return Err(format!("{model} exposes several ALSA MIDI ports"));
        }
    }
    let (device, midi, card) =
        selected.ok_or_else(|| format!("{model} exposes no ALSA MIDI port"))?;
    let dev = read_attr(&midi, "dev")?;
    let expected = dev
        .split_once(':')
        .and_then(|(major, minor)| Some(libc::makedev(major.parse().ok()?, minor.parse().ok()?)))
        .ok_or_else(|| format!("{model} ALSA MIDI port has an invalid device number"))?;
    let node =
        node_identity(&device).map_err(|error| format!("{model} ALSA MIDI port: {error}"))?;
    if node.rdev != expected {
        return Err(format!("{model} ALSA MIDI device number changed"));
    }
    let identity = AttachmentIdentity {
        device,
        node,
        usb: usb_inode,
        interface: Inode::read(&interface)?,
        card: Inode::read(&card)?,
        midi: Inode::read(&midi)?,
    };
    if Inode::read(&usb)? != identity.usb {
        return Err(format!("{model} USB attachment changed during discovery"));
    }
    Ok((name, address, identity))
}

#[cfg(any(test, not(feature = "test-support")))]
fn standard_midi_interface(interface: &Path) -> Result<bool, String> {
    if read_attr(interface, "bInterfaceClass")? != "01"
        || read_attr(interface, "bInterfaceSubClass")? != "03"
    {
        return Ok(false);
    }
    let driver = fs::read_link(interface.join("driver"))
        .map_err(|error| format!("USB MIDI driver unavailable: {error}"))?;
    Ok(matches!(
        driver.file_name().and_then(|name| name.to_str()),
        Some("snd-usb-audio" | "snd_usb_audio")
    ))
}
