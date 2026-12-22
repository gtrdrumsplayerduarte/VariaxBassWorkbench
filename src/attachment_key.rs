//! Attachment identity shared by device transports and desktop discovery.

pub use line6_devices::attachment_key::AttachmentKey;

/// Identity supplied by a native USB notification before Workbench has
/// assigned an attachment generation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PhysicalUsbIdentity {
    /// The same topology path used by the native inventory adapter. Some
    /// sources can also supply the departed device address.
    Path { path: String, address: Option<u8> },
    /// macOS notifications identify the particular I/O Registry object.
    RegistryId(u64),
    /// Windows inventory and Configuration Manager share a device instance ID.
    WindowsInstance(String),
}

impl PhysicalUsbIdentity {
    pub fn matches(&self, attachment: &AttachmentKey) -> bool {
        match self {
            Self::Path { path, address } => {
                attachment.path == *path
                    && address.is_none_or(|address| attachment.address == Some(address))
            }
            Self::RegistryId(id) => attachment.registry_id == Some(*id),
            Self::WindowsInstance(instance) => attachment.path.eq_ignore_ascii_case(instance),
        }
    }
}

/// Ordered physical notifications. An addition asks discovery to verify the
/// route; the event itself carries no identity or live-control proof.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PhysicalUsbEvent {
    Added(PhysicalUsbIdentity),
    Removed(PhysicalUsbIdentity),
}

impl From<line6_devices::transport::physical_usb::PhysicalUsbEvent> for PhysicalUsbEvent {
    fn from(event: line6_devices::transport::physical_usb::PhysicalUsbEvent) -> Self {
        use line6_devices::transport::physical_usb::{Attachment, Change};

        let identity = match event.attachment {
            Attachment::LinuxDevice { path, address } => {
                PhysicalUsbIdentity::Path { path, address }
            }
            Attachment::MacRegistryId(id) => PhysicalUsbIdentity::RegistryId(id),
            Attachment::WindowsInstance(id) => PhysicalUsbIdentity::WindowsInstance(id),
        };
        match event.change {
            Change::Added => Self::Added(identity),
            Change::Removed => Self::Removed(identity),
        }
    }
}
