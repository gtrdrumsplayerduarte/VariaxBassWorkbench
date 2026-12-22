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
}

impl PhysicalUsbIdentity {
    pub fn matches(&self, attachment: &AttachmentKey) -> bool {
        match self {
            Self::Path { path, address } => {
                attachment.path == *path
                    && address.is_none_or(|address| attachment.address == Some(address))
            }
            Self::RegistryId(id) => attachment.registry_id == Some(*id),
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
