//! Reconcile cached USB presence and attachment-scoped identity results.
pub(super) mod diagnostics;
mod identity;
mod inventory;
mod linux_guitar_watch;
pub(super) use inventory::InventoryRefresh;
use linux_guitar_watch::LinuxGuitarWatch;
#[cfg(all(feature = "usb", target_os = "macos", not(test)))]
mod macos_ordered;
mod notice;
#[cfg(all(feature = "usb", any(test, target_os = "linux", target_os = "macos")))]
pub(in crate::editor) mod ordered;
#[cfg(all(feature = "usb", target_os = "linux", not(test)))]
mod ordered_native;
#[cfg(all(
    feature = "usb",
    any(test, target_os = "linux", target_os = "macos", target_os = "windows")
))]
pub(in crate::editor) mod variax_companion;
pub(in crate::editor) use notice::Notice;
use notice::PodxtProgram;
#[cfg(feature = "usb")]
pub(crate) use notice::PodxtSaveIngress;
#[cfg(feature = "usb")]
pub(super) use notice::SaveListener;
#[cfg(feature = "usb")]
#[allow(unused_imports)]
pub(super) use notice::{FreshSavedSlot, SavedSlotRefresh};

use super::ProductFamily;
use identity::{Guitar, Identify, Job, JobKind, Outcome, PendingPodxtRelease, Worker};
#[cfg(all(test, feature = "usb"))]
pub(super) use identity::{pod::identify_and_release, simulate_podxt_startup};
use std::collections::BTreeMap;
#[cfg(all(feature = "usb", target_os = "linux"))]
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

pub(super) const PODXT_RELEASE_HUNG: &str =
    "PODxt Live MIDI port did not close. You may need to replug its USB cable.";
const MAC_USB_PREPARING: &str = "PODxt Live detected. Preparing its USB connection.";
const LINUX_GUITAR_ABSENT_INTERVAL: Duration = Duration::from_secs(3);
use line6_devices::family::variax::FOLLOW_PRESENCE_INTERVAL as LINUX_GUITAR_PRESENT_INTERVAL;

pub(super) const MAC_DISCOVERY_INTERVAL: Duration = Duration::from_millis(500);
use std::sync::Arc;
#[cfg(feature = "usb")]
use std::sync::atomic::AtomicBool;
use variax_workbench::device_probe::{MetadataError, UsbDevice};
use variax_workbench::firmware_notice::FirmwareNotice;
use variax_workbench::session_log::{
    ConnectionOutcome, ConnectionReason, ConnectionRoute, ConnectionStage, Endpoint,
    Operation as TraceOperation,
};

#[cfg(all(test, feature = "usb"))]
pub(super) use identity::StartupReport as SimulatedStartupReport;
#[cfg(test)]
pub(super) use identity::{
    Guitar as SimulatedGuitar, Job as SimulatedJob, JobKind as SimulatedJobKind,
    Outcome as SimulatedOutcome,
};
#[cfg(test)]
pub(super) use notice::Notice as SimulatedNotice;
#[cfg(all(test, feature = "usb"))]
pub(super) use notice::PodxtProgram as SimulatedPodxtProgram;

type UsbId = (u16, u16);

#[derive(Clone, Copy)]
pub(super) enum DeviceDiscovery {
    Automatic(UsbId),
    #[allow(dead_code)] // No manual profile until another offline device editor is registered.
    Manual(UsbId),
    ViaBridge(UsbId),
}

pub(super) struct DiscoveryProfile {
    pub family: &'static dyn ProductFamily,
    pub discovery: DeviceDiscovery,
}

pub(crate) use variax_workbench::attachment_key::AttachmentKey;
use variax_workbench::attachment_key::AttachmentRoutes;
use variax_workbench::attachment_key::PhysicalUsbIdentity;

#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub(crate) struct DeviceKey {
    pub attachment: AttachmentKey,
    pub family_id: &'static str,
    linked_generation: Option<u64>,
}

impl DeviceKey {
    /// Same model route within this process. Live proof still requires the
    /// full attachment key, including its USB and linked generations.
    pub fn same_session_route(&self, other: &Self) -> bool {
        self.family_id == other.family_id
            && self.attachment.standalone_variax == other.attachment.standalone_variax
            && self.attachment.path == other.attachment.path
            && self.attachment.routes == other.attachment.routes
            && self.attachment.is_macos_attachment() == other.attachment.is_macos_attachment()
            && self.linked_generation.is_some() == other.linked_generation.is_some()
    }

    pub fn podxt_upstream(&self) -> Option<Self> {
        self.linked_generation
            .filter(|_| !self.attachment.standalone_variax)
            .map(|_| Self {
                attachment: self.attachment.clone(),
                family_id: "podxt",
                linked_generation: None,
            })
    }
}

#[cfg(all(test, feature = "usb"))]
#[allow(
    dead_code,
    reason = "Used by the library fixture; the GUI test binary has a separate module copy"
)]
pub(crate) fn fixture_device_key(
    path: &str,
    address: u8,
    generation: u64,
    registry_id: Option<u64>,
    family: &'static str,
    linked: Option<u64>,
) -> DeviceKey {
    DeviceKey {
        attachment: AttachmentKey {
            path: path.into(),
            address: Some(address),
            generation,
            registry_id,
            standalone_variax: false,
            routes: if registry_id.is_some() {
                AttachmentRoutes::MAC_PODXT
            } else {
                AttachmentRoutes::LINUX_PODXT
            },
        },
        family_id: family,
        linked_generation: linked,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum DeviceSupport {
    IdentityPending,
    UsbOnly,
    PresenceUncertain,
    GuitarControlBlocked,
    Verified(&'static str),
    Refreshing(&'static str),
    UnverifiedGuitarFirmware(FirmwareNotice),
    FileEditingOnly,
}

#[derive(Clone, Debug)]
pub(super) struct DetectedDevice {
    pub key: DeviceKey,
    #[cfg(feature = "usb")]
    pub podxt_reply_pending: Arc<AtomicBool>,
    #[cfg(feature = "usb")]
    pub podxt_program: Option<PodxtProgram>,
    #[cfg(feature = "usb")]
    pub podxt_saves: Arc<PodxtSaveIngress>,
    #[cfg(all(
        feature = "usb",
        any(test, target_os = "linux", target_os = "macos", target_os = "windows")
    ))]
    pub variax_companion: Option<Arc<variax_companion::Dispatch>>,
    pub model: &'static str,
    pub support: DeviceSupport,
    pub guitar_status: Option<String>,
    pub mac_identity_details: Option<String>,
    pub guitar_warning: Option<FirmwareNotice>,
    pub pod_warning: Option<FirmwareNotice>,
    pub refresh_guitar: bool,
    pub show_guitar_retry: bool,
    pub retry_podxt_identity: bool,
    pub podxt_identity_busy: bool,
    pub podxt_still_starting: bool,
    #[cfg(feature = "usb")]
    pub podxt_identity_in_progress: bool,
}

#[cfg(any(test, target_os = "linux", all(target_os = "macos", feature = "usb")))]
fn adapter_routes(
    device: &UsbDevice,
    podxt: AttachmentRoutes,
    standalone_variax: line6_devices::session::RouteClass,
) -> AttachmentRoutes {
    if DetectionService::usb_id(device) == variax_workbench::device_probe::VARIAX_USB_INTERFACE {
        AttachmentRoutes::standalone_variax(standalone_variax)
    } else {
        podxt
    }
}

#[cfg(test)]
pub(in crate::editor) fn fixture_routes(
    registry_id: Option<u64>,
    device: &UsbDevice,
) -> AttachmentRoutes {
    use line6_devices::session::RouteClass;

    if registry_id.is_some() {
        adapter_routes(
            device,
            AttachmentRoutes::MAC_PODXT,
            RouteClass::MacVariaxUsbInterface,
        )
    } else {
        adapter_routes(
            device,
            AttachmentRoutes::LINUX_PODXT,
            RouteClass::LinuxVariaxUsbInterface,
        )
    }
}

pub(super) trait PresenceSource {
    #[cfg(any(test, target_os = "linux"))]
    fn metadata(&self) -> &dyn variax_workbench::device_probe::OsMetadataSource;

    #[cfg(any(test, target_os = "linux"))]
    fn usb_devices(&self) -> Result<Vec<UsbDevice>, MetadataError> {
        self.metadata().usb_devices()
    }

    #[cfg(not(any(test, target_os = "linux")))]
    fn usb_devices(&self) -> Result<Vec<UsbDevice>, MetadataError>;
    #[cfg(not(test))]
    fn usb_address(&self, path: &str) -> Option<u8>;

    #[cfg(test)]
    fn usb_address(&self, _path: &str) -> Option<u8> {
        None
    }

    fn usb_registry_id(&self, _path: &str) -> Option<u64> {
        None
    }

    fn attachment_routes(&self, _device: &UsbDevice) -> AttachmentRoutes;

    fn usb_open_candidate(&self, _path: &str) -> bool {
        true
    }

    fn observed_usb_coordinates(&self, path: &str) -> (Option<String>, Option<u8>) {
        (Some(path.into()), self.usb_address(path))
    }

    fn usb_readiness_reason(&self, _path: &str) -> Option<String> {
        None
    }

    #[cfg(test)]
    fn simulated_identity(&self, _job: &Job) -> Option<Outcome> {
        None
    }

    #[cfg(test)]
    fn simulated_notices(&self, _attachment: &AttachmentKey) -> Vec<Notice> {
        Vec::new()
    }
}

#[cfg(all(target_os = "linux", not(test)))]
struct CachedUsbPresence(variax_workbench::device_probe::LinuxSysfs);

#[cfg(all(target_os = "windows", not(test)))]
#[derive(Default)]
struct WindowsUsbPresence {
    /// Standalone Variax USB Interfaces that libusb can address through
    /// WinUSB, keyed by their bus/port path.
    #[cfg(feature = "usb")]
    variax: std::cell::RefCell<BTreeMap<String, (u8, u64)>>,
    #[cfg(feature = "usb")]
    podxt: std::cell::RefCell<BTreeMap<String, (u8, u64)>>,
}

#[cfg(all(feature = "usb", any(test, target_os = "windows")))]
pub(in crate::editor) fn windows_attachment_routes(
    device: &UsbDevice,
    winusb_candidate: bool,
) -> AttachmentRoutes {
    use line6_devices::{session::RouteClass, transport::usb::podxt_windows::Interface};
    use variax_workbench::device_probe::{PODXT_LIVE_USB, VARIAX_USB_INTERFACE};

    match (winusb_candidate, DetectionService::usb_id(device)) {
        (true, PODXT_LIVE_USB) => AttachmentRoutes {
            podxt_identity: Interface::PodxtMidi.route_class(),
            variax: Interface::Variax.route_class(),
            ..AttachmentRoutes::default()
        },
        (true, VARIAX_USB_INTERFACE) => {
            AttachmentRoutes::standalone_variax(RouteClass::WindowsVariaxUsbInterface)
        }
        _ => AttachmentRoutes::default(),
    }
}

#[cfg(all(target_os = "windows", not(test)))]
impl PresenceSource for WindowsUsbPresence {
    fn attachment_routes(&self, _device: &UsbDevice) -> AttachmentRoutes {
        #[cfg(feature = "usb")]
        return windows_attachment_routes(
            _device,
            self.winusb_location(&_device.sysfs_name).is_some(),
        );
        #[cfg(not(feature = "usb"))]
        AttachmentRoutes::default()
    }

    fn usb_devices(&self) -> Result<Vec<UsbDevice>, MetadataError> {
        use variax_workbench::hardware_gates::{Gate, run_if_unlocked};
        #[allow(unused_mut)]
        let mut devices: Vec<UsbDevice> = run_if_unlocked(
            Gate::OsDiscovery,
            line6_devices::transport::windows_inventory::inventory,
        )
        .map(|items| {
            items
                .into_iter()
                .map(|item| UsbDevice {
                    sysfs_name: item.instance,
                    vendor_id: 0x0e41,
                    product_id: item.product,
                    product: None,
                    bcd_device: None,
                    interfaces: Vec::new(),
                })
                .collect()
        })
        .map_err(MetadataError::Unreadable)?;
        #[cfg(feature = "usb")]
        {
            self.add_winusb_variax(&mut devices);
            self.add_winusb_podxt(&mut devices);
        }
        Ok(devices)
    }

    fn usb_address(&self, _path: &str) -> Option<u8> {
        #[cfg(feature = "usb")]
        return self.winusb_location(_path).map(|(address, _)| address);
        #[cfg(not(feature = "usb"))]
        None
    }

    #[cfg(feature = "usb")]
    fn usb_registry_id(&self, path: &str) -> Option<u64> {
        self.winusb_location(path).map(|(_, epoch)| epoch)
    }

    fn usb_open_candidate(&self, _path: &str) -> bool {
        #[cfg(feature = "usb")]
        return self.winusb_location(_path).is_some();
        #[cfg(not(feature = "usb"))]
        false
    }
}

#[cfg(all(target_os = "windows", feature = "usb", not(test)))]
impl WindowsUsbPresence {
    fn winusb_location(&self, path: &str) -> Option<(u8, u64)> {
        self.variax
            .borrow()
            .get(path)
            .copied()
            .or_else(|| self.podxt.borrow().get(path).copied())
    }

    fn add_winusb_podxt(&self, devices: &mut Vec<UsbDevice>) {
        use line6_devices::transport::usb::podxt_windows;
        use variax_workbench::hardware_gates::{Gate, run_if_unlocked};
        let mut podxt = self.podxt.borrow_mut();
        podxt.clear();
        let Ok(attachments) = run_if_unlocked(Gate::OsDiscovery, podxt_windows::attachments) else {
            return;
        };
        if attachments.is_empty() {
            return;
        }
        devices.retain(|device| (device.vendor_id, device.product_id) != (0x0e41, 0x4650));
        for attachment in attachments {
            podxt.insert(
                attachment.path.clone(),
                (attachment.address, attachment.epoch),
            );
            devices.push(UsbDevice {
                sysfs_name: attachment.path,
                vendor_id: 0x0e41,
                product_id: 0x4650,
                product: None,
                bcd_device: None,
                interfaces: Vec::new(),
            });
        }
    }

    /// Replace the passive Variax USB Interface entries with the exact libusb
    /// attachments while the Windows route switch is open. A closed switch or
    /// an unreadable libusb list leaves the passive entries untouched.
    fn add_winusb_variax(&self, devices: &mut Vec<UsbDevice>) {
        use variax_workbench::device_probe::VARIAX_USB_INTERFACE;
        use variax_workbench::hardware_gates::{
            Gate, run_if_unlocked, run_windows_variax_interface,
        };
        let mut variax = self.variax.borrow_mut();
        variax.clear();
        let Ok(attachments) = run_windows_variax_interface(|| {
            run_if_unlocked(
                Gate::OsDiscovery,
                line6_devices::transport::usb::variax_interface::attachments,
            )
        }) else {
            return;
        };
        if attachments.is_empty() {
            return;
        }
        devices.retain(|device| (device.vendor_id, device.product_id) != VARIAX_USB_INTERFACE);
        for attachment in attachments {
            let Some(epoch) = attachment.registry_id else {
                continue;
            };
            variax.insert(attachment.path.clone(), (attachment.address, epoch));
            devices.push(UsbDevice {
                sysfs_name: attachment.path,
                vendor_id: VARIAX_USB_INTERFACE.0,
                product_id: VARIAX_USB_INTERFACE.1,
                product: Some("Variax USB Interface".into()),
                bcd_device: None,
                interfaces: Vec::new(),
            });
        }
    }
}

#[cfg(all(target_os = "linux", not(test)))]
impl PresenceSource for CachedUsbPresence {
    fn attachment_routes(&self, device: &UsbDevice) -> AttachmentRoutes {
        use line6_devices::session::RouteClass;

        adapter_routes(
            device,
            AttachmentRoutes::LINUX_PODXT,
            RouteClass::LinuxVariaxUsbInterface,
        )
    }

    fn metadata(&self) -> &dyn variax_workbench::device_probe::OsMetadataSource {
        &self.0
    }

    fn usb_address(&self, path: &str) -> Option<u8> {
        self.0.usb_device_address(path)
    }
}

#[cfg(all(target_os = "macos", feature = "usb", not(test)))]
use line6_devices::transport::usb::{
    macos::{passive_readiness_message, single_podxt},
    macos_inventory::{ObservedPodxt, assess_candidate, connection_candidate},
};

#[cfg(all(target_os = "macos", feature = "usb", not(test)))]
#[derive(Default)]
struct MacUsbPresence {
    pods: std::cell::RefCell<BTreeMap<String, MacUsbObservation>>,
    variax: std::cell::RefCell<BTreeMap<String, (u8, u64)>>,
}

#[cfg(all(target_os = "macos", feature = "usb", not(test)))]
struct MacUsbObservation {
    record: ObservedPodxt,
    // Keep the reconciliation key in an incomplete scan. Readiness and the
    // exact opener still use freshly observed coordinates.
    retained_address: Option<u8>,
    readiness: Result<(), String>,
    publication_confirmed: bool,
}

#[cfg(all(target_os = "macos", feature = "usb", not(test)))]
impl PresenceSource for MacUsbPresence {
    fn attachment_routes(&self, device: &UsbDevice) -> AttachmentRoutes {
        use line6_devices::session::RouteClass;

        adapter_routes(
            device,
            AttachmentRoutes::MAC_PODXT,
            RouteClass::MacVariaxUsbInterface,
        )
    }

    fn usb_devices(&self) -> Result<Vec<UsbDevice>, MetadataError> {
        use variax_workbench::hardware_gates::{Gate, run_if_unlocked};
        let (records, direct, other) = run_if_unlocked(
            Gate::OsDiscovery,
            line6_devices::transport::usb::macos_inventory::vendor_inventory,
        )
        .map_err(MetadataError::Unreadable)?;
        let mut variax = self.variax.borrow_mut();
        variax.clear();
        let mut snapshot = self.pods.borrow_mut();
        let previous = std::mem::take(&mut *snapshot);
        let by_registry_id: BTreeMap<_, _> = previous
            .iter()
            .map(|(path, observation)| (observation.record.registry_id, (path, observation)))
            .collect();
        let mut devices: Vec<_> = records
            .iter()
            .enumerate()
            .map(|(index, record)| {
                let prior = by_registry_id.get(&record.registry_id);
                let route = record.route().filter(|route| {
                    records
                        .iter()
                        .filter(|other| other.route() == Some(route))
                        .count()
                        == 1
                        || prior.is_some_and(|(path, _)| path.as_str() == *route)
                });
                // Preserve the previous key through temporary ambiguity or
                // missing coordinates so it cannot rearm a terminal attempt.
                let retained = prior.map(|(path, _)| path.as_str()).filter(|path| {
                    record.route().is_none()
                        && records.iter().all(|other| other.route() != Some(path))
                });
                let path = route.or(retained).map_or_else(
                    || format!("macOS USB entry {}", record.registry_id),
                    str::to_owned,
                );
                let published = assess_candidate(&records, index);
                let publication_confirmed = published.is_ok();
                let already_published = prior.is_some_and(|(_, old)| {
                    old.publication_confirmed && old.record.matches_generation(record)
                });
                let candidate = if already_published {
                    published
                } else {
                    connection_candidate(&records, index)
                };
                snapshot.insert(
                    path.clone(),
                    MacUsbObservation {
                        record: record.clone(),
                        retained_address: record
                            .address
                            .or_else(|| prior.and_then(|(_, old)| old.retained_address)),
                        readiness: candidate
                            .map_err(|reason| passive_readiness_message(Some(reason)).into())
                            .and_then(|_| single_podxt(&records).map(|_| ())),
                        publication_confirmed: already_published || publication_confirmed,
                    },
                );
                UsbDevice {
                    sysfs_name: path,
                    vendor_id: 0x0e41,
                    product_id: 0x4650,
                    product: Some("PODxt Live".into()),
                    bcd_device: None,
                    interfaces: vec![],
                }
            })
            .collect();
        for attachment in direct {
            let Some(id) = attachment.registry_id else {
                continue;
            };
            variax.insert(attachment.path.clone(), (attachment.address, id));
            devices.push(UsbDevice {
                sysfs_name: attachment.path,
                vendor_id: 0x0e41,
                product_id: 0x534d,
                product: Some("Variax USB Interface".into()),
                bcd_device: None,
                interfaces: Vec::new(),
            });
        }
        for (registry_id, product_id) in other {
            devices.push(UsbDevice {
                sysfs_name: format!("macOS USB entry {registry_id}"),
                vendor_id: 0x0e41,
                product_id,
                product: None,
                bcd_device: None,
                interfaces: Vec::new(),
            });
        }
        Ok(devices)
    }

    fn usb_address(&self, path: &str) -> Option<u8> {
        self.variax
            .borrow()
            .get(path)
            .map(|&(address, _)| address)
            .or_else(|| self.pods.borrow().get(path)?.retained_address)
    }

    fn usb_registry_id(&self, path: &str) -> Option<u64> {
        self.variax
            .borrow()
            .get(path)
            .map(|&(_, id)| id)
            .or_else(|| Some(self.pods.borrow().get(path)?.record.registry_id))
    }

    fn usb_open_candidate(&self, path: &str) -> bool {
        self.variax.borrow().contains_key(path)
            || self
                .pods
                .borrow()
                .get(path)
                .is_some_and(|observation| observation.readiness.is_ok())
    }

    fn observed_usb_coordinates(&self, path: &str) -> (Option<String>, Option<u8>) {
        self.pods
            .borrow()
            .get(path)
            .map_or((None, None), |observation| {
                (
                    observation.record.route().map(str::to_owned),
                    observation.record.address,
                )
            })
    }

    fn usb_readiness_reason(&self, path: &str) -> Option<String> {
        let records = self.pods.borrow();
        let observation = records.get(path)?;
        Some(
            observation
                .readiness
                .as_ref()
                .map_or_else(String::clone, |()| {
                    if observation.publication_confirmed {
                        passive_readiness_message(None).into()
                    } else {
                        MAC_USB_PREPARING.into()
                    }
                }),
        )
    }
}

#[derive(Clone, Copy)]
pub(super) enum Scan {
    Automatic,
    Confirmed,
}

struct Attachment {
    key: AttachmentKey,
    // Keep unresolved PODxt replies with the physical generation, even
    // when no device tab is open.
    #[cfg(feature = "usb")]
    podxt_reply_pending: Arc<AtomicBool>,
    #[cfg(feature = "usb")]
    podxt_saves: Arc<PodxtSaveIngress>,
    usb: UsbDevice,
    bridge: Option<Bridge>,
    open_candidate: bool,
    readiness_reason: Option<String>,
    observed_coordinates: (Option<String>, Option<u8>),
    identity_started: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum GuitarIdentity {
    Verified(&'static str),
    Unverified(FirmwareNotice),
}

#[derive(Clone)]
enum VerificationCause {
    Parent(TraceOperation),
    Presence(TraceOperation),
}

impl VerificationCause {
    fn parent<'a>(
        cause: Option<&'a Self>,
        root: Option<&'a TraceOperation>,
    ) -> Option<&'a TraceOperation> {
        match cause {
            Some(Self::Parent(parent)) => Some(parent),
            _ => root,
        }
    }

    fn record_presence(cause: Option<&Self>, trace: &TraceOperation, job: &Job) {
        if let Some(Self::Presence(presence)) = cause {
            trace.connection_caused_by(
                diagnostics::route(&job.attachment, diagnostics::endpoint(job)),
                ConnectionStage::Verification,
                ConnectionOutcome::WaitingForVerification,
                ConnectionReason::PassiveNotice,
                presence,
            );
        }
    }
}

struct Bridge {
    queued: Option<JobKind>,
    running: Option<JobKind>,
    waiting_for_other_process: bool,
    mac_pod_silent: bool,
    pod: Option<&'static str>,
    guitar: Option<(u64, GuitarIdentity)>,
    guitar_verification_uncertain: bool,
    guitar_attention: bool,
    last_guitar: Option<&'static str>,
    status: String,
    firmware_warning: Option<FirmwareNotice>,
    pod_warning: Option<FirmwareNotice>,
    pod_starting_since: Option<Instant>,
    last_notice: Option<Notice>,
    podxt_program: Option<PodxtProgram>,
    running_guitar_invalidated: bool,
    suspended: bool,
    driver_unbound: bool,
    mac_pairing_error: Option<String>,
    linux_guitar_watch: Arc<LinuxGuitarWatch>,
    trace_cause: Option<VerificationCause>,
    #[cfg(all(
        feature = "usb",
        any(test, target_os = "linux", target_os = "macos", target_os = "windows")
    ))]
    companion: Arc<variax_companion::Dispatch>,
    #[cfg(all(
        feature = "usb",
        any(test, target_os = "linux", target_os = "macos", target_os = "windows")
    ))]
    companion_identity: Option<(Job, TraceOperation, std::sync::mpsc::Receiver<Outcome>)>,
}

impl Bridge {
    fn new(enabled: bool) -> Self {
        Self {
            queued: enabled.then_some(JobKind::Initial),
            running: None,
            waiting_for_other_process: false,
            mac_pod_silent: false,
            pod: None,
            guitar: None,
            guitar_verification_uncertain: false,
            guitar_attention: false,
            last_guitar: None,
            status: if enabled {
                "checking…"
            } else {
                "identity unavailable in this build"
            }
            .into(),
            firmware_warning: None,
            pod_warning: None,
            pod_starting_since: None,
            last_notice: None,
            podxt_program: None,
            running_guitar_invalidated: false,
            suspended: false,
            driver_unbound: false,
            mac_pairing_error: None,
            linux_guitar_watch: Arc::default(),
            trace_cause: None,
            #[cfg(all(
                feature = "usb",
                any(test, target_os = "linux", target_os = "macos", target_os = "windows")
            ))]
            companion: Arc::default(),
            #[cfg(all(
                feature = "usb",
                any(test, target_os = "linux", target_os = "macos", target_os = "windows")
            ))]
            companion_identity: None,
        }
    }

    fn pending(&self) -> bool {
        self.queued.is_some() || self.running.is_some()
    }

    fn checking_guitar(&self) -> bool {
        self.queued.is_some() || self.running.is_some_and(|kind| !kind.is_linux_poll())
    }

    fn can_refresh(&self) -> bool {
        self.pod.is_some() && !self.pending() && !self.suspended
    }

    fn can_queue_guitar_retry(&self, mac: bool) -> bool {
        self.can_refresh()
            || (mac
                && self.pod.is_some()
                && !self.suspended
                && self.queued.is_none()
                && self.running == Some(JobKind::PollLinuxGuitar))
    }

    // A silent optional guitar is ordinary PODxt-only use. Discovery still
    // runs: a VDI arrival is not guaranteed to produce a notice on every route.
    fn optional_guitar_unseen(&self) -> bool {
        self.pod.is_some()
            && self.guitar.is_none()
            && self.last_guitar.is_none()
            && !self.guitar_attention
            && !self.driver_unbound
            && !self.suspended
    }

    fn show_guitar_retry(&self) -> bool {
        self.pod.is_some()
            && !self.optional_guitar_unseen()
            && (self.guitar_verification_uncertain
                || self.driver_unbound
                || !matches!(self.guitar, Some((_, GuitarIdentity::Verified(_)))))
    }

    fn can_retry_guitar(&self, mac: bool) -> bool {
        self.show_guitar_retry() && self.can_queue_guitar_retry(mac)
    }

    fn linux_poll_kind(&self, binding_probe: bool) -> JobKind {
        if binding_probe
            && !self.guitar_verification_uncertain
            && matches!(self.guitar, Some((_, GuitarIdentity::Verified(_))))
        {
            JobKind::PollLinuxBinding
        } else {
            JobKind::PollLinuxGuitar
        }
    }

    fn complete_linux_poll(
        &mut self,
        job: &Job,
        outcome: Outcome,
        generation: &mut u64,
        now: Instant,
    ) {
        if !self.running_guitar_invalidated {
            match &outcome {
                Outcome::BindingObserved
                | Outcome::Finished {
                    guitar: Guitar::Verified(_),
                    ..
                } => {
                    self.linux_guitar_watch
                        .schedule(Some(now + LINUX_GUITAR_PRESENT_INTERVAL));
                }
                Outcome::Finished {
                    guitar: Guitar::Silent | Guitar::Incomplete,
                    ..
                } => {
                    self.linux_guitar_watch
                        .schedule(Some(now + LINUX_GUITAR_ABSENT_INTERVAL));
                }
                Outcome::Deferred | Outcome::OtherProcessBusy if job.kind.is_linux_poll() => {
                    self.running = None;
                    self.linux_guitar_watch
                        .schedule(Some(now + LINUX_GUITAR_ABSENT_INTERVAL));
                    return;
                }
                Outcome::Deferred | Outcome::OtherProcessBusy => {}
                _ => self.linux_guitar_watch.schedule(None),
            }
        }
        self.complete(job, outcome, generation);
    }

    fn complete(&mut self, job: &Job, outcome: Outcome, generation: &mut u64) {
        let kind = job.kind;
        let mac = job.attachment.is_macos_attachment();
        // A loss revokes guitar proof from work already in flight. Still
        // accept a release failure and keep the worker until it has returned.
        if std::mem::take(&mut self.running_guitar_invalidated) {
            self.running = None;
            match &outcome {
                // The manual request has yet to run an identity exchange.
                Outcome::Deferred | Outcome::OtherProcessBusy if kind.is_manual_guitar_check() => {}
                Outcome::Finished {
                    guitar: Guitar::DriverUnbound(_) | Guitar::CleanupFailed,
                    ..
                } => self.queued = None,
                _ => return,
            }
        }
        if kind == JobKind::Initial
            && !matches!(outcome, Outcome::Deferred | Outcome::OtherProcessBusy)
        {
            self.mac_pod_silent = matches!(outcome, Outcome::MacPodSilent);
        }
        match outcome {
            Outcome::BindingObserved => {
                self.running = None;
                self.waiting_for_other_process = false;
            }
            Outcome::Notices(_) | Outcome::ListenerCleanupFailed => {
                unreachable!("listener results have their own dispatch")
            }
            #[cfg(all(feature = "usb", any(test, target_os = "macos")))]
            Outcome::MacListenerUnavailable(_) => {
                unreachable!("listener results have their own dispatch")
            }
            Outcome::Deferred | Outcome::OtherProcessBusy => {
                self.running = None;
                self.queued = Some(kind);
                self.waiting_for_other_process = matches!(outcome, Outcome::OtherProcessBusy);
            }
            Outcome::MacCancelled { pod_firmware } => {
                self.running = None;
                self.waiting_for_other_process = false;
                if kind == JobKind::Initial {
                    self.pod = pod_firmware;
                }
                self.status = "Identification cancelled.".into();
            }
            Outcome::MacPodSilent => {
                self.running = None;
                self.waiting_for_other_process = false;
                self.pod = None;
                self.status = "PODxt Live interface 0 identity request sent. No reply in three seconds. USB release completed.".into();
            }
            Outcome::PodIdentityReleaseFailed => {
                self.suspend_after_podxt_release();
                self.status =
                    "PODxt Live identity connection release could not be verified.".into();
            }
            Outcome::PodIdentityReleaseHung(_) => {
                unreachable!("release lease has its own dispatch")
            }
            Outcome::UnverifiedPod(notice) => {
                self.running = None;
                self.waiting_for_other_process = false;
                self.pod = None;
                self.pod_starting_since = notice.podxt_below_floor().then(Instant::now);
                self.pod_warning = (!notice.podxt_below_floor()).then_some(notice);
                self.firmware_warning = None;
                self.status = if notice.podxt_below_floor() {
                    "PODxt Live is still starting."
                } else {
                    "identity check unavailable on this connection"
                }
                .into();
                self.guitar = None;
            }
            Outcome::Finished {
                pod_firmware,
                guitar,
            } => {
                self.running = None;
                self.waiting_for_other_process = false;
                self.firmware_warning = None;
                if kind == JobKind::Initial {
                    self.pod = pod_firmware;
                    self.pod_warning = None;
                    self.pod_starting_since = None;
                }
                self.driver_unbound = matches!(guitar, Guitar::DriverUnbound(_));
                match guitar {
                    Guitar::Incomplete => {
                        if self.guitar.is_some() {
                            self.mark_guitar_uncertain();
                        } else {
                            self.status =
                                "Guitar identity reply incomplete; checking again.".into();
                        }
                    }
                    // A silent Mac timed result has exhausted its same-open resend.
                    Guitar::Silent
                        if mac
                            && (self.last_notice == Some(Notice::Disconnected)
                                || kind == JobKind::PollLinuxGuitar
                                    && matches!(
                                        self.guitar,
                                        Some((_, GuitarIdentity::Verified(_)))
                                    )) =>
                    {
                        self.guitar = None;
                        self.guitar_verification_uncertain = false;
                        self.last_notice = Some(Notice::Disconnected);
                        self.status = "Guitar disconnected".into();
                    }
                    Guitar::Silent => {
                        if self.guitar.is_some() {
                            self.mark_guitar_uncertain();
                        } else {
                            self.guitar_verification_uncertain = false;
                            self.status = "no guitar answered".into();
                        }
                        if mac && self.guitar.is_none() {
                            let attempt = if matches!(
                                kind,
                                JobKind::RefreshGuitar | JobKind::PollLinuxGuitar
                            ) {
                                "One Variax identity request went unanswered"
                            } else {
                                "Two Variax identity requests went unanswered"
                            };
                            self.status = format!(
                                "{attempt} on PODxt Live interface 1. USB release completed."
                            );
                        }
                    }
                    Guitar::Verified(firmware) => {
                        self.guitar_attention = false;
                        self.remember_guitar(GuitarIdentity::Verified(firmware), generation);
                        self.last_guitar = Some(firmware);
                        self.status = if mac {
                            format!(
                                "Variax 600 {firmware} verified via PODxt Live interface 1. USB release completed."
                            )
                        } else {
                            format!("Variax 600 {firmware}")
                        };
                    }
                    Guitar::Unverified(reply) => {
                        self.guitar_attention = !reply.notice.recognized_read_only();
                        self.guitar_verification_uncertain = false;
                        if reply.is_variax {
                            self.remember_guitar(
                                GuitarIdentity::Unverified(reply.notice),
                                generation,
                            );
                        } else {
                            self.guitar = None;
                        }
                        self.firmware_warning = Some(reply.notice);
                        self.status = if reply.notice.recognized_read_only() {
                            reply.notice.message()
                        } else if mac {
                            "Variax identity reply unverified on PODxt Live interface 1. USB release completed.".into()
                        } else {
                            "identity unverified".into()
                        };
                    }
                    other => {
                        self.guitar_attention = true;
                        if !matches!(other, Guitar::CleanupFailed | Guitar::DriverUnbound(_)) {
                            self.guitar = None;
                        }
                        self.guitar_verification_uncertain = false;
                        self.status = match other {
                            Guitar::Unavailable(reason) | Guitar::DriverUnbound(reason) => reason,
                            Guitar::CleanupFailed => {
                                self.queued = None;
                                self.suspended = true;
                                if mac {
                                    let interface = u8::from(
                                        kind != JobKind::Initial || pod_firmware.is_some(),
                                    );
                                    format!(
                                        "PODxt Live interface {interface} cleanup failed. Reconnect PODxt Live USB to resume identity checks."
                                    )
                                } else {
                                    "USB cleanup failed. Guitar identity is suspended until USB reconnects.".into()
                                }
                            }
                            Guitar::Verified(_)
                            | Guitar::Unverified(_)
                            | Guitar::Silent
                            | Guitar::Incomplete => {
                                unreachable!()
                            }
                        };
                    }
                }
            }
        }
    }

    fn complete_standalone(&mut self, outcome: Outcome, generation: &mut u64, now: Instant) {
        self.running = None;
        self.waiting_for_other_process = false;
        match outcome {
            Outcome::BindingObserved | Outcome::Deferred | Outcome::OtherProcessBusy => {}
            Outcome::Finished { guitar, .. } => match guitar {
                Guitar::Verified(firmware) => {
                    self.remember_guitar(GuitarIdentity::Verified(firmware), generation);
                    self.status = format!("Variax 300/600 firmware {firmware} · hardware untested");
                }
                Guitar::Unverified(reply) if reply.is_variax => {
                    self.remember_guitar(GuitarIdentity::Unverified(reply.notice), generation);
                    self.status = reply.notice.message();
                }
                Guitar::CleanupFailed => {
                    self.suspended = true;
                    self.status =
                        "Variax USB Interface cleanup failed. Reconnect its USB cable.".into();
                }
                other => {
                    self.guitar = None;
                    self.guitar_verification_uncertain = false;
                    self.status = match other {
                        Guitar::Unavailable(message) => message,
                        Guitar::Silent => "No guitar detected on the Variax USB Interface.".into(),
                        _ => "Variax USB Interface guitar identity unverified.".into(),
                    };
                }
            },
            _ => {}
        }
        if !self.suspended {
            self.linux_guitar_watch
                .schedule(Some(now + MAC_DISCOVERY_INTERVAL));
        }
    }

    fn suspend_after_podxt_release(&mut self) {
        self.running = None;
        self.waiting_for_other_process = false;
        self.mac_pod_silent = false;
        self.pod = None;
        self.guitar = None;
        self.queued = None;
        self.suspended = true;
    }

    fn warn_release_hung(&mut self) {
        self.suspend_after_podxt_release();
        if let Some(notice) = self.pod_warning.take() {
            self.status = notice.message();
        }
        if !self.status.is_empty() && self.status != "checking…" {
            self.status.push(' ');
        } else {
            self.status.clear();
        }
        self.status.push_str(PODXT_RELEASE_HUNG);
    }

    fn podxt_identity_busy(&self) -> bool {
        self.pod.is_none() && self.waiting_for_other_process
    }

    fn mark_guitar_uncertain(&mut self) {
        self.guitar_verification_uncertain = true;
        self.status = "Guitar identity reply missing or incomplete; checking again.".into();
        #[cfg(all(
            feature = "usb",
            any(test, target_os = "linux", target_os = "macos", target_os = "windows")
        ))]
        self.companion.withhold_guitar_verification();
    }

    fn remember_guitar(&mut self, identity: GuitarIdentity, generation: &mut u64) {
        self.guitar_verification_uncertain = false;
        #[cfg(all(
            feature = "usb",
            any(test, target_os = "linux", target_os = "macos", target_os = "windows")
        ))]
        self.companion.accept_guitar_revalidation();
        // Explicit Refresh can establish presence without a return notice.
        if matches!(identity, GuitarIdentity::Verified(_))
            || self.last_notice == Some(Notice::Disconnected)
        {
            self.last_notice = Some(Notice::Connected);
        }
        // A different identity revokes the prior guitar generation, even
        // when the relay's USB coordinates never changed.
        let linked = self
            .guitar
            .filter(|(_, previous)| *previous == identity)
            .map_or_else(
                || {
                    *generation += 1;
                    *generation
                },
                |(linked, _)| linked,
            );
        self.guitar = Some((linked, identity));
    }

    fn observe_notice(&mut self, notice: Notice) {
        if self.last_notice.replace(notice) == Some(notice) {
            return;
        }
        self.linux_guitar_watch.invalidate();
        self.trace_cause = None;
        #[cfg(all(
            feature = "usb",
            any(test, target_os = "linux", target_os = "macos", target_os = "windows")
        ))]
        {
            self.companion.cancel_identity();
            self.running_guitar_invalidated |= self.companion_identity.is_some();
            if notice == Notice::Disconnected {
                self.companion.observe_presence(notice);
            }
        }
        match notice {
            Notice::Disconnected => {
                self.guitar_verification_uncertain = false;
                self.guitar = None;
                self.firmware_warning = None;
                self.queued = self.queued.filter(|kind| kind.is_manual_guitar_check());
                if self.queued.is_none() {
                    self.waiting_for_other_process = false;
                }
                self.running_guitar_invalidated |= self.running.is_some();
                if !self.suspended && !self.driver_unbound {
                    self.status = "disconnected".into();
                    self.linux_guitar_watch
                        .advance_deadline(Instant::now() + LINUX_GUITAR_ABSENT_INTERVAL);
                }
            }
            Notice::Connected if !self.suspended && !self.driver_unbound => {
                if self.queued.is_none()
                    && (self.running.is_none() || self.running_guitar_invalidated)
                {
                    self.queued = Some(JobKind::VerifyGuitarOnReturn);
                }
            }
            Notice::Connected => {}
            Notice::PodxtProgram(_) => unreachable!("program changes have their own dispatch"),
        }
    }

    #[cfg(all(
        feature = "usb",
        any(test, target_os = "linux", target_os = "macos", target_os = "windows")
    ))]
    fn observe_monitor_notice(&mut self, notice: Notice) {
        if notice == Notice::Connected {
            // A short unplug can leave the old guitar visible. Withhold its
            // proof until this new presence hint has been verified.
            if self.guitar.is_some() {
                self.mark_guitar_uncertain();
            }
            self.last_notice = None;
        }
        self.observe_notice(notice);
    }

    fn label(&self) -> String {
        self.label_with_status(None, false)
    }

    fn label_with_status(&self, readiness: Option<&str>, mac: bool) -> String {
        let holding_loss =
            self.running_guitar_invalidated && self.last_notice == Some(Notice::Disconnected);
        let status = if let Some(reason) = readiness {
            reason.to_owned()
        } else if self.checking_guitar() && !holding_loss {
            if self.waiting_for_other_process && mac {
                "PODxt Live is busy with another operation. Wait for it to finish.".into()
            } else if self.waiting_for_other_process {
                "checking… (waiting for the rig)".into()
            } else if mac {
                match self.running.or(self.queued) {
                    Some(JobKind::Initial) if self.status == "checking…" => {
                        "Checking PODxt Live identity on USB interface 0…".into()
                    }
                    Some(JobKind::RefreshGuitar) => {
                        "Checking Variax identity through PODxt Live USB interface 1…".into()
                    }
                    _ => format!("Checking again. Previous status: {}", self.status),
                }
            } else {
                "checking…".into()
            }
        } else {
            self.status.clone()
        };
        let mut label = if mac {
            status
        } else {
            format!("Guitar: {status}")
        };
        if let Some(firmware) = self.last_guitar
            && (readiness.is_some()
                || self.checking_guitar()
                || self.guitar_verification_uncertain
                || !matches!(self.guitar, Some((_, GuitarIdentity::Verified(_)))))
        {
            label.push_str(&format!(" · last verified Variax 600 {firmware}"));
        }
        if mac && let Some(error) = &self.mac_pairing_error {
            label.push_str(" · Paired USB unavailable. Using standalone checked USB. ");
            label.push_str(error);
        }
        label
    }

    #[cfg(all(feature = "usb", any(test, target_os = "macos")))]
    fn mac_listener_unavailable(&mut self, error: String) {
        self.mac_pairing_error = Some(error);
        if self.guitar.is_none() && self.queued.is_none() && !self.suspended {
            self.queued = Some(JobKind::DiscoverGuitar);
        }
    }
}

#[cfg(all(feature = "usb", target_os = "linux"))]
enum LaunchRecovery {
    AwaitingInventory,
    Eligible(AttachmentKey, Arc<AtomicBool>),
    Closed,
}

pub(super) struct DetectionService {
    source: inventory::Source,
    attachments: BTreeMap<String, Attachment>,
    retired_usb: BTreeMap<String, (AttachmentKey, UsbId)>,
    known: BTreeMap<DeviceKey, DetectedDevice>,
    generation: u64,
    identify: Option<Identify>,
    worker: Option<Worker>,
    next_mac_identity: Option<Instant>,
    trace_root: Option<TraceOperation>,
    pending_podxt_release: Option<PendingPodxtRelease>,
    inventory_current: bool,
    #[cfg(all(feature = "usb", target_os = "linux"))]
    launch_recovery: LaunchRecovery,
    #[cfg(all(feature = "usb", target_os = "macos", not(test)))]
    mac_quit_deadline: Option<Instant>,
}

impl DetectionService {
    pub fn platform() -> Option<Self> {
        #[cfg(all(target_os = "linux", not(test)))]
        {
            if !variax_workbench::device_probe::live_stage_available(
                variax_workbench::device_probe::Stage::UsbRecognition,
            ) {
                return None;
            }
            Some(Self::background(Box::new(CachedUsbPresence(
                variax_workbench::device_probe::LinuxSysfs::new(),
            ))))
        }
        #[cfg(all(target_os = "macos", feature = "usb", not(test)))]
        {
            variax_workbench::macos_usb_available()
                .then(|| Self::background(Box::new(MacUsbPresence::default())))
        }
        #[cfg(all(target_os = "windows", not(test)))]
        {
            Some(Self::background(Box::new(WindowsUsbPresence::default())))
        }
        #[cfg(not(any(
            all(target_os = "linux", not(test)),
            all(target_os = "macos", feature = "usb", not(test)),
            all(target_os = "windows", not(test))
        )))]
        {
            None
        }
    }

    #[cfg(test)]
    pub fn new(source: Box<dyn PresenceSource>) -> Self {
        Self::with_source(inventory::Source::InlineFixture(source))
    }

    #[cfg(any(
        target_os = "linux",
        target_os = "windows",
        test,
        all(target_os = "macos", feature = "usb")
    ))]
    pub fn background(source: Box<dyn PresenceSource + Send>) -> Self {
        Self::with_source(inventory::Source::background(source))
    }

    #[cfg(any(
        target_os = "linux",
        target_os = "windows",
        test,
        all(target_os = "macos", feature = "usb")
    ))]
    fn with_source(source: inventory::Source) -> Self {
        Self {
            source,
            attachments: BTreeMap::new(),
            retired_usb: BTreeMap::new(),
            known: BTreeMap::new(),
            generation: 0,
            #[cfg(not(all(target_os = "windows", not(test), not(feature = "usb"))))]
            identify: identity::platform(),
            #[cfg(all(target_os = "windows", not(test), not(feature = "usb")))]
            identify: None,
            worker: None,
            next_mac_identity: None,
            trace_root: None,
            pending_podxt_release: None,
            inventory_current: false,
            #[cfg(all(feature = "usb", target_os = "linux"))]
            launch_recovery: LaunchRecovery::AwaitingInventory,
            #[cfg(all(feature = "usb", target_os = "macos", not(test)))]
            mac_quit_deadline: None,
        }
    }

    #[cfg(all(test, feature = "usb"))]
    pub(super) fn with_fixture_worker(mut self, identify: Identify) -> Self {
        self.identify = Some(identify);
        self
    }

    pub fn set_trace_root(&mut self, operation: &TraceOperation) {
        self.trace_root.get_or_insert_with(|| operation.clone());
    }

    fn trace_operation(&self, endpoint: Endpoint) -> TraceOperation {
        self.trace_root.as_ref().map_or_else(
            || TraceOperation::begin(endpoint),
            |root| root.child(endpoint),
        )
    }

    fn trace_identity(&self, job: &Job) -> TraceOperation {
        let endpoint = diagnostics::endpoint(job);
        let cause = self
            .attachments
            .get(&job.attachment.path)
            .filter(|attachment| attachment.key == job.attachment)
            .and_then(|attachment| attachment.bridge.as_ref())
            .and_then(|bridge| bridge.trace_cause.as_ref())
            .filter(|_| job.kind != JobKind::Listen);
        let trace = VerificationCause::parent(cause, self.trace_root.as_ref()).map_or_else(
            || TraceOperation::begin(endpoint),
            |parent| parent.child(endpoint),
        );
        VerificationCause::record_presence(cause, &trace, job);
        trace
    }

    fn usb_id(usb: &UsbDevice) -> UsbId {
        (usb.vendor_id, usb.product_id)
    }

    pub fn passive_pods(&self) -> impl Iterator<Item = &DetectedDevice> {
        self.known.values().filter(|device| {
            device.key.attachment.is_macos_attachment() && device.key.linked_generation.is_none()
        })
    }

    pub fn workbench_hd_observation(
        &self,
    ) -> variax_workbench::workbench_hd_device_info::Observation {
        if !self.inventory_current {
            return Default::default();
        }
        variax_workbench::workbench_hd_device_info::from_passive_usb(
            self.attachments
                .values()
                .map(|attachment| (attachment.usb.vendor_id, attachment.usb.product_id)),
        )
    }

    pub fn unsupported_inventory(&self) -> impl Iterator<Item = (DeviceKey, String)> + '_ {
        self.attachments.values().filter_map(|attachment| {
            use variax_workbench::device_probe::{
                Line6Product, classify_line6_usb, line6_usb_label,
            };
            let usb = &attachment.usb;
            let class = classify_line6_usb(usb.vendor_id, usb.product_id)?;
            if matches!(class, Line6Product::Admitted) {
                return None;
            }
            Some((
                DeviceKey {
                    attachment: attachment.key.clone(),
                    family_id: "line6-unsupported",
                    linked_generation: None,
                },
                line6_usb_label(usb.vendor_id, usb.product_id)?,
            ))
        })
    }

    /// File-only products are visible in the cached inventory before the
    /// user chooses whether to open their editor.
    pub fn offline_inventory<'a>(
        &'a self,
        profiles: &'a [DiscoveryProfile],
    ) -> impl Iterator<Item = (DeviceKey, &'static str)> + 'a {
        self.attachments.values().flat_map(|attachment| {
            profiles.iter().filter_map(move |profile| {
                let DeviceDiscovery::Manual(id) = profile.discovery else {
                    return None;
                };
                if id != Self::usb_id(&attachment.usb) {
                    return None;
                }
                let family = profile.family.info();
                Some((
                    DeviceKey {
                        attachment: attachment.key.clone(),
                        family_id: family.id,
                        linked_generation: None,
                    },
                    family.title,
                ))
            })
        })
    }

    pub fn firmware_notices(&self) -> impl Iterator<Item = FirmwareNotice> + '_ {
        self.attachments
            .values()
            .filter_map(|attachment| attachment.bridge.as_ref())
            .flat_map(|bridge| {
                [bridge.pod_warning, bridge.firmware_warning]
                    .into_iter()
                    .flatten()
            })
    }

    #[cfg(all(test, feature = "usb"))]
    pub fn refresh(
        &mut self,
        scan: Scan,
        profiles: &[DiscoveryProfile],
    ) -> Result<Vec<DetectedDevice>, MetadataError> {
        self.refresh_at(scan, profiles, Instant::now())
    }

    #[cfg(test)]
    pub(super) fn refresh_at(
        &mut self,
        scan: Scan,
        profiles: &[DiscoveryProfile],
        now: Instant,
    ) -> Result<Vec<DetectedDevice>, MetadataError> {
        let snapshot = inventory::capture(
            self.source
                .inline_fixture()
                .expect("inline test inventory source"),
            profiles,
        );
        self.apply_inventory(scan, profiles, now, snapshot, None)
    }

    pub fn physical_usb_removed(
        &mut self,
        identity: &PhysicalUsbIdentity,
        profiles: &[DiscoveryProfile],
    ) -> Option<Vec<DetectedDevice>> {
        let path = self.attachments.values().find_map(|attachment| {
            identity
                .matches(&attachment.key)
                .then(|| attachment.key.path.clone())
        })?;
        let removed = self.attachments.remove(&path).expect("matched attachment");
        self.retired_usb
            .insert(path, (removed.key.clone(), Self::usb_id(&removed.usb)));
        Self::retire_usb_attachment(self.trace_root.as_ref(), &removed);
        self.reconcile_inventory_worker();
        // Rebuild from the remaining cached devices without starting a scan
        // or reinterpreting a physical notification as verification.
        self.rebuild_devices(Scan::Automatic, profiles);
        Some(self.known.values().cloned().collect())
    }

    pub fn physical_usb_added(&mut self, identity: &PhysicalUsbIdentity) {
        self.retired_usb
            .retain(|_, (key, _)| !identity.matches(key));
    }

    pub fn physical_usb_stream_lost(&mut self) {
        // A lost stream may have skipped an add. Let a fresh passive scan
        // verify the returned device under a new attachment generation.
        self.retired_usb.clear();
    }

    fn apply_inventory(
        &mut self,
        scan: Scan,
        profiles: &[DiscoveryProfile],
        now: Instant,
        snapshot: inventory::Snapshot,
        scan_trace: Option<&TraceOperation>,
    ) -> Result<Vec<DetectedDevice>, MetadataError> {
        self.inventory_current = snapshot.is_ok();
        let mut listed = match snapshot {
            Ok(listed) => listed,
            Err(error) => {
                for attachment in self.attachments.values_mut() {
                    #[cfg(feature = "usb")]
                    attachment.podxt_saves.interrupt();
                    if let Some(bridge) = &mut attachment.bridge {
                        bridge.linux_guitar_watch.invalidate();
                        #[cfg(all(
                            feature = "usb",
                            any(
                                test,
                                target_os = "linux",
                                target_os = "macos",
                                target_os = "windows"
                            )
                        ))]
                        {
                            bridge.companion.stop();
                            bridge.running_guitar_invalidated |=
                                bridge.companion_identity.is_some();
                        }
                    }
                }
                if let Some(worker) = &mut self.worker
                    && worker.job.attachment.is_macos_attachment()
                {
                    worker.revoke_observation();
                    let key = worker.job.attachment.clone();
                    if let Some(bridge) = self.bridge_mut(&key) {
                        bridge.running = None;
                        bridge.status = "PODxt Live USB identity unverified".into();
                    }
                } else if let Some(worker) = &mut self.worker
                    && (worker.job.kind == JobKind::Listen || worker.job.kind.is_linux_poll())
                {
                    worker.revoke_observation();
                }
                return Err(error);
            }
        };
        // A scan can still list a removed device while native inventory
        // catches up. Ignore that incarnation until an add or a changed
        // snapshot supplies new presence evidence.
        self.retired_usb.retain(|path, (key, id)| {
            let still_lists_removed = listed.get(path).is_some_and(|observation| {
                observation.address == key.address
                    && observation.registry_id == key.registry_id
                    && Self::usb_id(&observation.usb) == *id
            });
            if still_lists_removed {
                listed.remove(path);
            }
            still_lists_removed
        });
        let confirmed = match scan {
            Scan::Confirmed => scan_trace,
            Scan::Automatic => None,
        };
        self.refresh_attachments(listed, confirmed);
        #[cfg(all(feature = "usb", target_os = "linux"))]
        self.update_launch_recovery();
        #[cfg(test)]
        if matches!(scan, Scan::Automatic)
            && let Some(source) = self.source.inline_fixture()
        {
            let batches: Vec<_> = self
                .attachments
                .values()
                .map(|attachment| {
                    (
                        attachment.key.clone(),
                        source.simulated_notices(&attachment.key),
                    )
                })
                .collect();
            for (key, notices) in batches {
                self.apply_linux_notices(&key, notices, None);
            }
        }
        #[cfg(all(feature = "usb", any(test, target_os = "linux", target_os = "macos")))]
        {
            let presence: Vec<_> = self
                .attachments
                .values()
                .map(|attachment| {
                    (
                        attachment.key.clone(),
                        attachment
                            .podxt_saves
                            .ordered
                            .take_presence(&attachment.key),
                    )
                })
                .collect();
            for (key, notices) in presence {
                self.apply_ordered_notices(&key, notices, None);
            }
            let programs: Vec<_> = self
                .attachments
                .values()
                .filter_map(|attachment| {
                    attachment
                        .podxt_saves
                        .ordered
                        .take_program()
                        .filter(|_| attachment.open_candidate)
                        .map(|program| (attachment.key.clone(), program))
                })
                .collect();
            for (key, program) in programs {
                self.apply_ordered_notices(&key, vec![Notice::PodxtProgram(program)], None);
            }
        }
        let waiting_for_other_process = self.finish_worker(now);
        self.collect_linux_guitar_watch(now);
        #[cfg(all(
            feature = "usb",
            any(test, target_os = "linux", target_os = "macos", target_os = "windows")
        ))]
        self.collect_companion_identity(now);
        if matches!(scan, Scan::Automatic) && !waiting_for_other_process {
            #[cfg(all(
                feature = "usb",
                any(test, target_os = "linux", target_os = "macos", target_os = "windows")
            ))]
            self.schedule_companion_identity(now);
            self.start_queued(now);
        }
        self.rebuild_devices(scan, profiles);
        Ok(self.known.values().cloned().collect())
    }

    fn refresh_attachments(
        &mut self,
        listed: BTreeMap<String, inventory::Observation>,
        confirmed: Option<&TraceOperation>,
    ) {
        // An absence or changed attachment identity starts a new generation.
        // Published interface availability is independent of that identity.
        let mut previous = std::mem::take(&mut self.attachments);
        let trace_root = self.trace_root.clone();
        for (path, observation) in listed {
            let inventory::Observation {
                usb,
                automatic,
                address,
                registry_id,
                routes,
                open_candidate,
                readiness_reason,
                observed_coordinates,
            } = observation;
            let id = Self::usb_id(&usb);
            let can_identify = self.identify.is_some() || cfg!(test);
            let attachment = match previous.remove(&path) {
                Some(mut existing)
                    if Self::usb_id(&existing.usb) == id
                        && existing.key.address == address
                        && existing.key.registry_id == registry_id
                        && existing.key.routes == routes =>
                {
                    #[cfg(feature = "usb")]
                    if !open_candidate {
                        existing.podxt_saves.interrupt();
                    }
                    if (existing.open_candidate != open_candidate) && existing.bridge.is_some() {
                        Self::trace_usb_presence(
                            trace_root.as_ref(),
                            &existing.key,
                            if open_candidate {
                                ConnectionOutcome::Observed
                            } else {
                                ConnectionOutcome::Unverified
                            },
                        );
                    }
                    if let Some(bridge) = &mut existing.bridge {
                        if !open_candidate {
                            bridge.linux_guitar_watch.invalidate();
                            #[cfg(all(
                                feature = "usb",
                                any(
                                    test,
                                    target_os = "linux",
                                    target_os = "macos",
                                    target_os = "windows"
                                )
                            ))]
                            {
                                bridge.companion.stop();
                                bridge.running_guitar_invalidated |=
                                    bridge.companion_identity.is_some();
                            }
                            // Withdraw the connection while readiness is uncertain.
                            // Ignore an in-flight result even if readiness returns
                            // before its worker has given the interface back.
                            if bridge.running.take().is_some() {
                                bridge.status = "PODxt Live USB identity unverified".into();
                            }
                        } else if !existing.open_candidate
                            && (!existing.identity_started || existing.key.standalone_variax)
                            && can_identify
                        {
                            bridge.queued = Some(JobKind::Initial);
                            if let Some(trace) = confirmed {
                                bridge.trace_cause = Some(VerificationCause::Parent(trace.clone()));
                            }
                        }
                    }
                    Attachment {
                        usb,
                        open_candidate,
                        readiness_reason,
                        observed_coordinates,
                        ..existing
                    }
                }
                replaced => {
                    use variax_workbench::device_probe::{Line6Product, classify_line6_usb};
                    if let Some(classification) = classify_line6_usb(id.0, id.1) {
                        let reason = match classification {
                            Line6Product::Admitted => ConnectionReason::Line6Admitted,
                            Line6Product::SupportedPendingRoute(_) => {
                                ConnectionReason::Line6SupportedPendingRoute
                            }
                            Line6Product::Known(names) if names.len() > 1 => {
                                ConnectionReason::Line6Ambiguous
                            }
                            Line6Product::Known(_) => ConnectionReason::Line6KnownUnsupported,
                            Line6Product::Unknown => ConnectionReason::Line6Unknown,
                        };
                        trace_root
                            .as_ref()
                            .map_or_else(
                                || TraceOperation::begin(Endpoint::Workbench),
                                |root| root.child(Endpoint::Workbench),
                            )
                            .connection_reason(
                                ConnectionRoute::Unspecified,
                                ConnectionStage::Presence,
                                ConnectionOutcome::Observed,
                                reason,
                            );
                    }
                    if let Some(replaced) = &replaced {
                        Self::retire_usb_attachment(trace_root.as_ref(), replaced);
                    }
                    self.generation += 1;
                    let key = AttachmentKey {
                        path: path.clone(),
                        address,
                        generation: self.generation,
                        registry_id,
                        routes,
                        standalone_variax: id
                            == variax_workbench::device_probe::VARIAX_USB_INTERFACE,
                    };
                    if automatic {
                        Self::trace_usb_presence(
                            trace_root.as_ref(),
                            &key,
                            ConnectionOutcome::Observed,
                        );
                    }
                    Attachment {
                        key,
                        #[cfg(feature = "usb")]
                        podxt_reply_pending: Arc::default(),
                        #[cfg(feature = "usb")]
                        podxt_saves: Arc::default(),
                        usb,
                        bridge: automatic.then(|| {
                            let mut bridge = Bridge::new(open_candidate && can_identify);
                            if bridge.queued.is_some() {
                                bridge.trace_cause =
                                    confirmed.cloned().map(VerificationCause::Parent);
                            }
                            bridge
                        }),
                        open_candidate,
                        readiness_reason,
                        observed_coordinates,
                        identity_started: false,
                    }
                }
            };
            self.attachments.insert(path, attachment);
        }
        for removed in previous.values() {
            Self::retire_usb_attachment(trace_root.as_ref(), removed);
        }
        self.reconcile_inventory_worker();
    }

    fn trace_usb_presence(
        trace: Option<&TraceOperation>,
        key: &AttachmentKey,
        outcome: ConnectionOutcome,
    ) {
        let endpoint = if key.standalone_variax {
            Endpoint::Variax
        } else {
            Endpoint::Podxt
        };
        trace
            .map_or_else(
                || TraceOperation::begin(endpoint),
                |root| root.child(endpoint),
            )
            .connection(
                diagnostics::route(key, endpoint),
                ConnectionStage::Presence,
                outcome,
            );
    }

    fn retire_usb_attachment(trace: Option<&TraceOperation>, removed: &Attachment) {
        #[cfg(feature = "usb")]
        removed.podxt_saves.interrupt();
        if let Some(bridge) = &removed.bridge {
            bridge.linux_guitar_watch.invalidate();
            #[cfg(all(feature = "usb", any(test, target_os = "linux", target_os = "macos")))]
            bridge.companion.stop();
            Self::trace_usb_presence(trace, &removed.key, ConnectionOutcome::Detached);
        }
    }

    fn reconcile_inventory_worker(&mut self) {
        if let Some(worker) = &mut self.worker {
            let same_attachment = self
                .attachments
                .get(&worker.job.attachment.path)
                .is_some_and(|attachment| {
                    attachment.key == worker.job.attachment && attachment.open_candidate
                });
            let ambiguous_bridge = !worker.job.attachment.standalone_variax
                && (worker.job.kind == JobKind::Listen || worker.job.kind.is_linux_poll())
                && self
                    .attachments
                    .values()
                    .filter(|attachment| {
                        attachment.bridge.is_some() && !attachment.key.standalone_variax
                    })
                    .count()
                    != 1;
            if ambiguous_bridge
                || !same_attachment
                    && (worker.job.attachment.standalone_variax
                        || worker.job.attachment.is_macos_attachment()
                        || (worker.job.kind == JobKind::Listen || worker.job.kind.is_linux_poll()))
            {
                if let Some(attachment) = self.attachments.get_mut(&worker.job.attachment.path)
                    && attachment.key == worker.job.attachment
                {
                    #[cfg(feature = "usb")]
                    attachment.podxt_saves.interrupt();
                    if let Some(bridge) = &mut attachment.bridge {
                        bridge.linux_guitar_watch.invalidate();
                        #[cfg(all(
                            feature = "usb",
                            any(
                                test,
                                target_os = "linux",
                                target_os = "macos",
                                target_os = "windows"
                            )
                        ))]
                        {
                            bridge.companion.stop();
                            bridge.running_guitar_invalidated |=
                                bridge.companion_identity.is_some();
                        }
                    }
                }
                worker.revoke_observation();
            } else if !same_attachment {
                worker.cancel();
            }
        }
    }

    #[cfg(all(feature = "usb", target_os = "linux"))]
    fn update_launch_recovery(&mut self) {
        match &self.launch_recovery {
            LaunchRecovery::AwaitingInventory => {
                // Initial device readiness may lag behind the USB inventory.
                let mut relays = self.attachments.values().filter(|attachment| {
                    attachment.bridge.is_some()
                        && !attachment.key.standalone_variax
                        && !attachment.key.is_macos_attachment()
                });
                self.launch_recovery = match (relays.next(), relays.next()) {
                    (Some(relay), None) if relay.key.address.is_some() => {
                        LaunchRecovery::Eligible(relay.key.clone(), Arc::new(AtomicBool::new(true)))
                    }
                    _ => LaunchRecovery::Closed,
                };
            }
            LaunchRecovery::Eligible(key, permission)
                if !self
                    .attachments
                    .get(&key.path)
                    .is_some_and(|entry| entry.key == *key) =>
            {
                permission.store(false, Ordering::Relaxed);
                self.launch_recovery = LaunchRecovery::Closed;
            }
            _ => {}
        }
    }

    #[cfg(all(feature = "usb", target_os = "linux"))]
    fn launch_recovery_permission(&self, job: &Job) -> Option<Arc<AtomicBool>> {
        match &self.launch_recovery {
            LaunchRecovery::Eligible(key, permission)
                if job.kind == JobKind::Initial && job.attachment == *key =>
            {
                Some(Arc::clone(permission))
            }
            _ => None,
        }
    }

    #[cfg(test)]
    pub fn attachment_key(&self, path: &str) -> AttachmentKey {
        self.attachments[path].key.clone()
    }

    fn bridge_mut(&mut self, key: &AttachmentKey) -> Option<&mut Bridge> {
        self.attachments
            .get_mut(&key.path)
            .filter(|attachment| &attachment.key == key)?
            .bridge
            .as_mut()
    }

    fn apply_linux_notices(
        &mut self,
        key: &AttachmentKey,
        notices: Vec<Notice>,
        listener: Option<&TraceOperation>,
    ) {
        if !key.is_macos_attachment() {
            self.apply_ordered_notices(key, notices, listener);
        }
    }

    fn apply_ordered_notices(
        &mut self,
        key: &AttachmentKey,
        notices: Vec<Notice>,
        listener: Option<&TraceOperation>,
    ) {
        if notices.is_empty()
            || self
                .attachments
                .values()
                .filter(|attachment| {
                    attachment.bridge.is_some() && !attachment.key.standalone_variax
                })
                .count()
                != 1
        {
            return;
        }
        let listener = listener.or_else(|| {
            self.worker
                .as_ref()
                .filter(|worker| {
                    worker.job.kind == JobKind::Listen && worker.job.attachment == *key
                })
                .map(|worker| &worker.trace)
        });
        let source = listener.or(self.trace_root.as_ref());
        if let Some(bridge) = self
            .attachments
            .get_mut(&key.path)
            .filter(|attachment| attachment.key == *key && attachment.open_candidate)
            .and_then(|attachment| attachment.bridge.as_mut())
            .filter(|bridge| bridge.pod.is_some())
        {
            for notice in notices {
                if let Notice::PodxtProgram(program) = notice {
                    if bridge.pod == Some("3.01")
                        && bridge
                            .podxt_program
                            .is_none_or(|last| last.observed_at <= program.observed_at)
                    {
                        bridge.podxt_program = Some(program);
                    }
                } else {
                    if bridge.last_notice != Some(notice) {
                        let trace = source.map_or_else(
                            || TraceOperation::begin(Endpoint::Variax),
                            |source| source.child(Endpoint::Variax),
                        );
                        trace.connection_reason(
                            diagnostics::route(key, Endpoint::Variax),
                            ConnectionStage::Presence,
                            if notice == Notice::Disconnected {
                                ConnectionOutcome::Detached
                            } else {
                                ConnectionOutcome::Observed
                            },
                            ConnectionReason::PassiveNotice,
                        );
                        bridge.observe_notice(notice);
                        if (notice == Notice::Connected
                            && bridge.queued == Some(JobKind::VerifyGuitarOnReturn))
                            || (notice == Notice::Disconnected
                                && bridge.queued.is_none()
                                && !bridge.suspended
                                && !bridge.driver_unbound)
                        {
                            bridge.trace_cause = Some(VerificationCause::Presence(trace));
                        }
                    }
                }
            }
        }
    }

    /// Invalidate the previously verified guitar for a matching Follow notice.
    /// Update the cached devices so the shell can reconcile without opening a link.
    pub fn report_guitar_disconnect(
        &mut self,
        key: &DeviceKey,
        profiles: &[DiscoveryProfile],
    ) -> Option<Vec<DetectedDevice>> {
        if !self.known.contains_key(key) {
            return None;
        }
        let ordered = !key.attachment.is_macos_attachment();
        #[cfg(all(
            feature = "usb",
            any(test, target_os = "linux", target_os = "macos", target_os = "windows")
        ))]
        let ordered = ordered || self.mac_paired_relay() == Some(&key.attachment);
        let trace = self.trace_operation(Endpoint::Variax);
        let generation = key.linked_generation?;
        let bridge = self.bridge_mut(&key.attachment)?;
        if !matches!(bridge.guitar, Some((linked, GuitarIdentity::Verified(_))) if linked == generation)
        {
            return None;
        }
        trace.connection(
            diagnostics::route(&key.attachment, Endpoint::Variax),
            ConnectionStage::Presence,
            ConnectionOutcome::Detached,
        );
        if key.attachment.standalone_variax {
            bridge.guitar = None;
            bridge.status = "Guitar disconnected from the Variax USB Interface.".into();
            bridge.queued = Some(JobKind::DiscoverGuitar);
        } else if ordered {
            bridge.observe_notice(Notice::Disconnected);
            if bridge.linux_guitar_watch.deadline().is_none()
                && !bridge.suspended
                && !bridge.driver_unbound
            {
                bridge
                    .linux_guitar_watch
                    .schedule(Some(Instant::now() + LINUX_GUITAR_ABSENT_INTERVAL));
            }
        } else {
            bridge.guitar = None;
            bridge.status = "disconnected".into();
            if bridge.can_refresh() {
                bridge.queued = Some(JobKind::DiscoverGuitar);
            }
        }
        bridge.trace_cause = Some(VerificationCause::Presence(trace));
        self.rebuild_devices(Scan::Automatic, profiles);
        Some(self.known.values().cloned().collect())
    }

    /// A checked Follow preflight miss withdraws control proof for the current
    /// attachment. The paced identity watcher can verify this same row again.
    pub fn report_guitar_identity_miss(
        &mut self,
        key: &DeviceKey,
        profiles: &[DiscoveryProfile],
        now: Instant,
        reason: line6_devices::family::variax::FollowIdentityMiss,
        trace: &TraceOperation,
        stage: ConnectionStage,
    ) -> Option<Vec<DetectedDevice>> {
        if !self.known.contains_key(key) {
            return None;
        }
        let generation = key.linked_generation?;
        let bridge = self.bridge_mut(&key.attachment)?;
        if !matches!(bridge.guitar, Some((linked, GuitarIdentity::Verified(_))) if linked == generation)
            || bridge.suspended
            || bridge.driver_unbound
        {
            return None;
        }
        // A pending result from before the Follow miss cannot restore proof.
        bridge.linux_guitar_watch.invalidate();
        bridge.running_guitar_invalidated |= bridge.running.is_some();
        #[cfg(all(
            feature = "usb",
            any(test, target_os = "linux", target_os = "macos", target_os = "windows")
        ))]
        bridge.companion.cancel_identity();
        bridge.mark_guitar_uncertain();
        bridge.trace_cause = Some(VerificationCause::Parent(trace.clone()));
        let route = diagnostics::route(&key.attachment, Endpoint::Variax);
        use line6_devices::family::variax::FollowIdentityMiss;
        let (outcome, reason_for_log) = match reason {
            FollowIdentityMiss::Silent => (
                ConnectionOutcome::Unverified,
                ConnectionReason::IdentitySilent,
            ),
            FollowIdentityMiss::Partial => (
                ConnectionOutcome::Incomplete,
                ConnectionReason::IdentityIncomplete,
            ),
        };
        trace.connection_reason(route, stage, outcome, reason_for_log);
        trace.connection_retry(
            route,
            stage,
            reason_for_log,
            std::num::NonZeroU32::MIN,
            LINUX_GUITAR_ABSENT_INTERVAL,
        );
        bridge.status = match reason {
            line6_devices::family::variax::FollowIdentityMiss::Silent => {
                "Guitar identity did not answer; checking again.".into()
            }
            line6_devices::family::variax::FollowIdentityMiss::Partial => {
                "Guitar identity was incomplete; checking again.".into()
            }
        };
        bridge
            .linux_guitar_watch
            .schedule(Some(now + LINUX_GUITAR_ABSENT_INTERVAL));
        self.rebuild_devices(Scan::Automatic, profiles);
        Some(self.known.values().cloned().collect())
    }

    pub fn needs_guitar_driver_consent(&mut self, key: &AttachmentKey) -> bool {
        self.bridge_mut(key)
            .is_some_and(|bridge| bridge.can_refresh() && bridge.driver_unbound)
    }

    pub fn queue_guitar_refresh(&mut self, key: &AttachmentKey, reattach: bool) -> bool {
        if !self
            .attachments
            .get(&key.path)
            .is_some_and(|attachment| attachment.open_candidate)
        {
            return false;
        }
        let Some(bridge) = self.bridge_mut(key).filter(|bridge| {
            bridge.can_queue_guitar_retry(key.is_macos_attachment())
                && bridge.driver_unbound == reattach
        }) else {
            return false;
        };
        bridge.linux_guitar_watch.invalidate();
        bridge.queued = Some(if reattach {
            JobKind::ReattachGuitarDriver
        } else {
            JobKind::RefreshGuitar
        });
        #[cfg(all(
            feature = "usb",
            any(test, target_os = "linux", target_os = "macos", target_os = "windows")
        ))]
        if !reattach && bridge.companion.owns(key) {
            return true;
        }
        self.cancel_listener();
        true
    }

    fn cancel_listener(&self) {
        if let Some(worker) = &self.worker
            && worker.job.kind == JobKind::Listen
        {
            worker.cancel();
        }
    }

    #[cfg(all(test, feature = "usb"))]
    pub fn linux_guitar_watch_for_test(&self, key: &AttachmentKey) -> Arc<LinuxGuitarWatch> {
        let attachment = &self.attachments[&key.path];
        assert_eq!(&attachment.key, key);
        Arc::clone(&attachment.bridge.as_ref().unwrap().linux_guitar_watch)
    }

    #[cfg(all(test, feature = "usb"))]
    pub fn simulate_mac_timed_result(
        &mut self,
        key: &AttachmentKey,
        guitar: Guitar,
        profiles: &[DiscoveryProfile],
    ) -> Vec<DetectedDevice> {
        assert!(key.is_macos_attachment());
        let bridge = self.bridge_mut(key).unwrap();
        bridge.running = Some(JobKind::PollLinuxGuitar);
        let job = Job {
            attachment: key.clone(),
            kind: JobKind::PollLinuxGuitar,
        };
        self.apply_outcome(
            job,
            Outcome::Finished {
                pod_firmware: None,
                guitar,
            },
            Instant::now(),
        );
        self.rebuild_devices(Scan::Automatic, profiles);
        self.known.values().cloned().collect()
    }

    #[cfg(all(test, feature = "usb"))]
    pub fn make_mac_identity_due(&mut self) {
        self.next_mac_identity = None;
    }

    #[cfg(all(test, feature = "usb"))]
    pub fn make_linux_guitar_poll_due(&mut self, key: &AttachmentKey) {
        self.linux_guitar_watch_for_test(key)
            .schedule(Some(Instant::now()));
    }

    fn collect_linux_guitar_watch(&mut self, now: Instant) {
        let root = self.trace_root.as_ref();
        for attachment in self.attachments.values_mut() {
            let Some(bridge) = &mut attachment.bridge else {
                continue;
            };
            let Some(outcome) = bridge.linux_guitar_watch.take_completed() else {
                continue;
            };
            let cleanup_failed = linux_guitar_watch::needs_cleanup(&outcome);
            if cleanup_failed {
                bridge.queued = None;
            } else if !attachment.open_candidate || !bridge.can_refresh() {
                continue;
            }
            let job = Job {
                attachment: attachment.key.clone(),
                kind: JobKind::PollLinuxGuitar,
            };
            let trace = root.map_or_else(
                || TraceOperation::begin(Endpoint::Variax),
                |root| root.child(Endpoint::Variax),
            );
            diagnostics::result(&trace, &job, &outcome, None);
            bridge.complete_linux_poll(&job, outcome, &mut self.generation, now);
        }
    }

    #[cfg(test)]
    fn apply_outcome(&mut self, job: Job, outcome: Outcome, now: Instant) {
        let trace = self.trace_identity(&job);
        if let Some(bridge) = self.bridge_mut(&job.attachment) {
            bridge.trace_cause = None;
        }
        diagnostics::started(&trace, &job);
        let outcome = diagnostics::timed_check(&trace, &job, || false, || outcome);
        let guitar = (job.kind == JobKind::Initial).then(|| trace.child(Endpoint::Variax));
        self.apply_outcome_traced(job, outcome, now, &trace, guitar.as_ref());
    }

    fn apply_outcome_traced(
        &mut self,
        job: Job,
        outcome: Outcome,
        now: Instant,
        trace: &TraceOperation,
        guitar: Option<&TraceOperation>,
    ) {
        if let Outcome::PodIdentityReleaseHung(release) = outcome {
            self.pending_podxt_release = Some(release);
            if let Some(bridge) = self.bridge_mut(&job.attachment) {
                bridge.warn_release_hung();
            }
            return;
        }
        let Some(attachment) = self
            .attachments
            .get_mut(&job.attachment.path)
            .filter(|attachment| attachment.key == job.attachment && attachment.open_candidate)
        else {
            diagnostics::record(trace, &job, ConnectionOutcome::Stale);
            return;
        };
        if let Some(bridge) = &mut attachment.bridge {
            if job.attachment.standalone_variax {
                if std::mem::take(&mut bridge.running_guitar_invalidated)
                    && !linux_guitar_watch::needs_cleanup(&outcome)
                {
                    bridge.running = None;
                    diagnostics::record(trace, &job, ConnectionOutcome::Stale);
                } else {
                    diagnostics::result(trace, &job, &outcome, guitar);
                    bridge.complete_standalone(outcome, &mut self.generation, now);
                }
                return;
            }
            if bridge.running_guitar_invalidated && !linux_guitar_watch::needs_cleanup(&outcome) {
                diagnostics::record(trace, &job, ConnectionOutcome::Stale);
            } else {
                diagnostics::result(trace, &job, &outcome, guitar);
            }
            let retry = if job.attachment.is_macos_attachment() {
                match (&outcome, job.kind) {
                    (Outcome::MacPodSilent, JobKind::Initial) => Some(JobKind::Initial),
                    (
                        Outcome::Finished {
                            guitar: Guitar::Silent | Guitar::Incomplete,
                            ..
                        },
                        JobKind::Initial | JobKind::DiscoverGuitar,
                    ) => Some(JobKind::DiscoverGuitar),
                    _ => None,
                }
            } else {
                None
            };
            if !job.attachment.is_macos_attachment() {
                let retrying = matches!(
                    &outcome,
                    Outcome::Finished {
                        guitar: Guitar::Silent | Guitar::Incomplete,
                        ..
                    }
                ) || job.kind.is_linux_poll()
                    && matches!(&outcome, Outcome::Deferred | Outcome::OtherProcessBusy);
                if retrying && !bridge.running_guitar_invalidated {
                    diagnostics::reason(
                        trace,
                        &job,
                        ConnectionOutcome::RetryScheduled,
                        ConnectionReason::Rearmed,
                    );
                    bridge.trace_cause = Some(VerificationCause::Parent(trace.clone()));
                }
                bridge.complete_linux_poll(&job, outcome, &mut self.generation, now);
            } else {
                bridge.complete(&job, outcome, &mut self.generation);
                #[cfg(all(feature = "usb", target_os = "macos", not(test)))]
                if bridge.guitar.is_some() && !bridge.suspended {
                    bridge
                        .linux_guitar_watch
                        .schedule(Some(now + LINUX_GUITAR_PRESENT_INTERVAL));
                }
            }
            if let Some(kind) = retry
                && (kind == JobKind::Initial || bridge.pod.is_some())
            {
                bridge.queued = Some(kind);
                self.next_mac_identity = Some(now + MAC_DISCOVERY_INTERVAL);
                diagnostics::reason(
                    trace,
                    &job,
                    ConnectionOutcome::RetryScheduled,
                    ConnectionReason::Rearmed,
                );
                bridge.trace_cause = Some(VerificationCause::Parent(trace.clone()));
            }
        }
    }

    pub(super) fn waiting_for_startup_report(&self) -> bool {
        self.worker
            .as_ref()
            .is_some_and(|worker| worker.job.kind == JobKind::Initial)
    }

    pub(super) fn poll_startup_report(
        &mut self,
        profiles: &[DiscoveryProfile],
    ) -> Option<Vec<DetectedDevice>> {
        if !self.inventory_current || !self.publish_startup_report(Instant::now()) {
            return None;
        }
        self.rebuild_devices(Scan::Automatic, profiles);
        Some(self.known.values().cloned().collect())
    }

    fn publish_startup_report(&mut self, now: Instant) -> bool {
        if !self.inventory_current {
            return false;
        }
        let Some(worker) = &mut self.worker else {
            return false;
        };
        let Some(outcome) = worker.early_outcome() else {
            return false;
        };
        if worker.observation_revoked() || worker.quitting() {
            return false;
        }
        let job = worker.job.clone();
        let trace = worker.trace.clone();
        let guitar = worker.guitar_trace.clone();
        match outcome {
            identity::StartupReport::Terminal(outcome) => {
                worker.early_published = true;
                self.apply_outcome_traced(job, outcome, now, &trace, guitar.as_ref());
                true
            }
            identity::StartupReport::MacPodReady(firmware) => {
                let Some(attachment) =
                    self.attachments
                        .get_mut(&job.attachment.path)
                        .filter(|attachment| {
                            attachment.key == job.attachment && attachment.open_candidate
                        })
                else {
                    return false;
                };
                let Some(bridge) = attachment.bridge.as_mut() else {
                    return false;
                };
                if job.kind != JobKind::Initial
                    || !job.attachment.is_macos_attachment()
                    || bridge.running != Some(JobKind::Initial)
                    || bridge.running_guitar_invalidated
                    || bridge.suspended
                {
                    return false;
                }
                bridge.pod = Some(firmware);
                bridge.pod_warning = None;
                true
            }
        }
    }

    pub(super) fn queue_podxt_identity_retry(
        &mut self,
        key: &DeviceKey,
        parent: TraceOperation,
    ) -> bool {
        if !self.inventory_current
            || !self
                .known
                .get(key)
                .is_some_and(|device| device.retry_podxt_identity)
        {
            return false;
        }
        let Some(bridge) = self.bridge_mut(&key.attachment) else {
            return false;
        };
        if !bridge.pending() {
            bridge.pod_starting_since = None;
            bridge.queued = Some(JobKind::Initial);
        }
        // On macOS the existing automatic retry owns the cadence.
        if bridge.queued == Some(JobKind::Initial) {
            bridge.trace_cause = Some(VerificationCause::Parent(parent));
        }
        true
    }

    pub(super) fn startup_release_hung(&self) -> bool {
        self.pending_podxt_release.is_some()
    }

    pub(super) fn release_hung_startup_lease_for_exit(&mut self) {
        self.pending_podxt_release = None;
    }

    fn finish_worker(&mut self, now: Instant) -> bool {
        if self
            .pending_podxt_release
            .as_ref()
            .is_some_and(|release| !release.still_releasing())
        {
            self.pending_podxt_release = None;
        }
        self.publish_startup_report(now);
        if !self.worker.as_ref().is_some_and(Worker::finished) {
            return false;
        }
        let worker = self.worker.take().expect("finished worker");
        let revoked = worker.observation_revoked();
        let quitting = worker.quitting();
        let trace = worker.trace.clone();
        let guitar = worker.guitar_trace.clone();
        let early_published = worker.early_published;
        let (job, outcome) = worker.finish();
        let detached = revoked
            && !quitting
            && self
                .attachments
                .get(&job.attachment.path)
                .is_none_or(|attachment| attachment.key != job.attachment);
        if detached {
            diagnostics::reason(
                &trace,
                &job,
                ConnectionOutcome::Detached,
                ConnectionReason::ObservedDetach,
            );
        } else if revoked || quitting {
            diagnostics::reason(
                &trace,
                &job,
                if quitting {
                    ConnectionOutcome::Cancelled
                } else {
                    ConnectionOutcome::Stale
                },
                if quitting {
                    ConnectionReason::ApplicationQuit
                } else {
                    ConnectionReason::LeaseLost
                },
            );
            if linux_guitar_watch::needs_cleanup(&outcome)
                || matches!(
                    outcome,
                    Outcome::ListenerCleanupFailed | Outcome::PodIdentityReleaseFailed
                )
            {
                diagnostics::reason(
                    &trace,
                    &job,
                    ConnectionOutcome::CleanupFailed,
                    ConnectionReason::CleanupFailed,
                );
            }
        }
        match outcome {
            Outcome::Notices(notices) => {
                if !revoked && !quitting {
                    self.apply_linux_notices(&job.attachment, notices, Some(&trace));
                }
                return false;
            }
            #[cfg(all(feature = "usb", any(test, target_os = "macos")))]
            Outcome::MacListenerUnavailable(error) => {
                diagnostics::record(&trace, &job, ConnectionOutcome::Unavailable);
                if !revoked
                    && !quitting
                    && let Some(bridge) = self.bridge_mut(&job.attachment)
                {
                    bridge.mac_listener_unavailable(error);
                }
                return false;
            }
            Outcome::ListenerCleanupFailed => {
                if !revoked && !quitting {
                    diagnostics::reason(
                        &trace,
                        &job,
                        ConnectionOutcome::CleanupFailed,
                        ConnectionReason::CleanupFailed,
                    );
                }
                if let Some(bridge) = self.bridge_mut(&job.attachment) {
                    // No automatic exchange may follow an unchecked listener release.
                    bridge.linux_guitar_watch.take_completed();
                    bridge.linux_guitar_watch.schedule(None);
                    bridge.queued = None;
                    bridge.suspended = true;
                    bridge.status = if job.attachment.is_macos_attachment() {
                        "Paired USB cleanup failed. Quit and reopen Workbench before using the rig."
                            .into()
                    } else {
                        "PODxt MIDI listener release failed. Reconnect PODxt Live USB to resume guitar identity checks.".into()
                    };
                }
                return false;
            }
            _ => {}
        }
        if job.kind.is_linux_poll()
            && (revoked
                || quitting
                || !self
                    .bridge_mut(&job.attachment)
                    .is_some_and(|bridge| bridge.running == Some(job.kind)))
        {
            if let Some(bridge) = self
                .attachments
                .get_mut(&job.attachment.path)
                .filter(|attachment| attachment.key == job.attachment)
                .and_then(|attachment| attachment.bridge.as_mut())
            {
                bridge.running = None;
                bridge.running_guitar_invalidated = false;
                if matches!(
                    &outcome,
                    Outcome::Finished {
                        guitar: Guitar::CleanupFailed | Guitar::DriverUnbound(_),
                        ..
                    }
                ) {
                    bridge.linux_guitar_watch.schedule(None);
                    bridge.queued = None;
                    bridge.complete(&job, outcome, &mut self.generation);
                } else if bridge.linux_guitar_watch.deadline().is_some() {
                    bridge
                        .linux_guitar_watch
                        .schedule(Some(now + LINUX_GUITAR_ABSENT_INTERVAL));
                }
            }
            return false;
        }
        if job.attachment.is_macos_attachment()
            && (quitting
                || !self
                    .bridge_mut(&job.attachment)
                    .is_some_and(|bridge| bridge.running == Some(job.kind)))
        {
            self.finish_invalidated(job, outcome, revoked, now, &trace);
            return false;
        }
        if early_published
            && !matches!(
                outcome,
                Outcome::PodIdentityReleaseFailed | Outcome::PodIdentityReleaseHung(_)
            )
        {
            return false;
        }
        let waiting_for_other_process = matches!(outcome, Outcome::OtherProcessBusy);
        self.apply_outcome_traced(job, outcome, now, &trace, guitar.as_ref());
        waiting_for_other_process
    }

    fn finish_invalidated(
        &mut self,
        job: Job,
        outcome: Outcome,
        revoked: bool,
        now: Instant,
        trace: &TraceOperation,
    ) {
        let Some(bridge) = self
            .attachments
            .get_mut(&job.attachment.path)
            .filter(|attachment| attachment.key == job.attachment)
            .and_then(|attachment| attachment.bridge.as_mut())
        else {
            return;
        };
        bridge.running = None;
        match outcome {
            Outcome::Deferred
            | Outcome::OtherProcessBusy
            | Outcome::MacCancelled { .. }
            | Outcome::MacPodSilent
            | Outcome::Finished {
                guitar: Guitar::Silent | Guitar::Incomplete | Guitar::Verified(_),
                ..
            } if revoked
                && !bridge.suspended
                && (job.kind == JobKind::Initial
                    || (job.kind == JobKind::DiscoverGuitar && bridge.pod.is_some())) =>
            {
                // The worker gave back its link or stopped before opening it.
                // Restart from the last accepted stage without adopting revoked proof.
                bridge.queued = Some(job.kind);
                bridge.trace_cause = Some(VerificationCause::Parent(trace.clone()));
                diagnostics::reason(
                    trace,
                    &job,
                    ConnectionOutcome::RetryScheduled,
                    ConnectionReason::Rearmed,
                );
                self.next_mac_identity = Some(now + MAC_DISCOVERY_INTERVAL);
            }
            Outcome::UnverifiedPod(_) | Outcome::PodIdentityReleaseFailed => {
                bridge.queued = None;
                bridge.complete(&job, outcome, &mut self.generation);
            }
            Outcome::Finished {
                guitar:
                    guitar @ (Guitar::Unverified(_)
                    | Guitar::Unavailable(_)
                    | Guitar::DriverUnbound(_)
                    | Guitar::CleanupFailed),
                ..
            } => {
                bridge.queued = None;
                bridge.complete(
                    &job,
                    Outcome::Finished {
                        pod_firmware: bridge.pod,
                        guitar,
                    },
                    &mut self.generation,
                );
            }
            _ => {}
        }
    }

    /// Stop active identity work while quit confirmations are still pending.
    /// The passive listener may own the editor's Variax interface, so leave it
    /// running until the editors have begun closing.
    pub fn cancel_identity_for_quit(&mut self) -> bool {
        if self
            .worker
            .as_ref()
            .is_some_and(|worker| worker.job.kind == JobKind::Listen)
        {
            false
        } else {
            self.cancel_for_quit()
        }
    }

    /// Delay quit until the endpoint and the shared lock have been released.
    pub fn cancel_for_quit(&mut self) -> bool {
        if let Some(worker) = &mut self.worker {
            worker.cancel_for_quit();
        }
        for attachment in self.attachments.values() {
            if let Some(bridge) = &attachment.bridge {
                bridge.linux_guitar_watch.invalidate();
            }
        }
        let now = Instant::now();
        self.finish_worker(now);
        #[cfg(all(feature = "usb", target_os = "macos", not(test)))]
        if self.worker.as_ref().is_some_and(is_mac_listener) {
            let deadline = self
                .mac_quit_deadline
                .get_or_insert(now + Duration::from_secs(2));
            if now >= *deadline {
                eprintln!(
                    "Paired USB cleanup did not finish before the Quit deadline. The worker retains the rig until cleanup or process exit."
                );
                if let Some(worker) = self.worker.take() {
                    diagnostics::reason(
                        &worker.trace,
                        &worker.job,
                        ConnectionOutcome::CleanupFailed,
                        ConnectionReason::QuitDeadline,
                    );
                }
            }
        }
        self.worker.is_some()
    }

    fn note_identity_started(&mut self, job: &Job) {
        if job.kind == JobKind::Initial
            && let Some(attachment) = self.attachments.get_mut(&job.attachment.path)
        {
            attachment.identity_started = true;
        }
    }

    fn only_relay(&self) -> Option<&Attachment> {
        let mut bridges = self
            .attachments
            .values()
            .filter(|attachment| attachment.bridge.is_some() && !attachment.key.standalone_variax);
        let (Some(attachment), None) = (bridges.next(), bridges.next()) else {
            return None;
        };
        (attachment.open_candidate && attachment.key.address.is_some()).then_some(attachment)
    }

    fn only_linux_relay(&self) -> Option<&Attachment> {
        self.only_relay()
            .filter(|attachment| !attachment.key.is_macos_attachment())
    }

    #[cfg(any(test, feature = "usb"))]
    pub fn paired_relay(&self) -> Option<&AttachmentKey> {
        #[cfg(all(
            feature = "usb",
            any(test, target_os = "linux", target_os = "macos", target_os = "windows")
        ))]
        if let Some(key) = self.mac_paired_relay() {
            return Some(key);
        }
        let attachment = self.only_linux_relay()?;
        let bridge = attachment.bridge.as_ref()?;
        (bridge.pod == Some("3.01")).then_some(&attachment.key)
    }

    #[cfg(all(
        feature = "usb",
        any(test, target_os = "linux", target_os = "macos", target_os = "windows")
    ))]
    fn verified_paired_relay(&self) -> Option<&Attachment> {
        let attachment = self.only_relay()?;
        let bridge = attachment.bridge.as_ref()?;
        (bridge.pod == Some("3.01") && !bridge.suspended).then_some(attachment)
    }

    #[cfg(all(
        feature = "usb",
        any(test, target_os = "linux", target_os = "macos", target_os = "windows")
    ))]
    pub fn mac_paired_relay(&self) -> Option<&AttachmentKey> {
        self.verified_paired_relay()
            .filter(|attachment| attachment.key.is_macos_attachment())
            .filter(|attachment| {
                mac_companion_eligible(
                    attachment,
                    attachment.bridge.as_ref().expect("verified bridge"),
                )
            })
            .map(|attachment| &attachment.key)
    }

    #[cfg(all(feature = "usb", target_os = "macos", not(test)))]
    fn start_mac_listener(&mut self, now: Instant) -> bool {
        if self.worker.is_some() {
            return false;
        }
        let Some(key) = self.mac_paired_relay().cloned() else {
            return false;
        };
        if self.next_mac_identity.is_some_and(|next| now < next) {
            return true;
        }
        let attachment = &self.attachments[&key.path];
        let ingress = Arc::clone(&attachment.podxt_saves);
        if ingress.initial_refresh_decision() {
            return true;
        }
        let pending = Arc::clone(&attachment.podxt_reply_pending);
        let companion = Arc::clone(
            &attachment
                .bridge
                .as_ref()
                .expect("verified relay")
                .companion,
        );
        let job = Job {
            attachment: key.clone(),
            kind: JobKind::Listen,
        };
        self.next_mac_identity = Some(now + MAC_DISCOVERY_INTERVAL);
        self.mac_quit_deadline = None;
        let trace = self.trace_operation(Endpoint::Podxt);
        match Worker::start_traced(job, trace, move |job, cancel, trace, _, _| {
            macos_ordered::listen(job, cancel, &ingress, &pending, &companion, trace)
        }) {
            Ok(worker) => self.worker = Some(worker),
            Err(error) => {
                if let Some(bridge) = self.bridge_mut(&key) {
                    bridge.mac_listener_unavailable(format!(
                        "Could not start paired USB worker: {error}."
                    ));
                }
                return false;
            }
        }
        true
    }

    #[cfg(all(
        feature = "usb",
        any(test, target_os = "linux", target_os = "macos", target_os = "windows")
    ))]
    fn collect_companion_identity(&mut self, now: Instant) {
        use std::sync::mpsc::TryRecvError;
        for attachment in self.attachments.values_mut() {
            let Some(bridge) = &mut attachment.bridge else {
                continue;
            };
            let Some((_, _, result)) = &bridge.companion_identity else {
                continue;
            };
            let outcome = match result.try_recv() {
                Ok(outcome) => outcome,
                Err(TryRecvError::Empty) => continue,
                Err(TryRecvError::Disconnected) => Outcome::Deferred,
            };
            let (job, trace, _) = bridge
                .companion_identity
                .take()
                .expect("checked companion result");
            if bridge.suspended || !attachment.open_candidate {
                diagnostics::record(&trace, &job, ConnectionOutcome::Stale);
                bridge.running = None;
                bridge.running_guitar_invalidated = false;
                continue;
            }
            if bridge.running_guitar_invalidated && !linux_guitar_watch::needs_cleanup(&outcome) {
                diagnostics::record(&trace, &job, ConnectionOutcome::Stale);
            } else {
                diagnostics::result(&trace, &job, &outcome, None);
            }
            if !bridge.running_guitar_invalidated
                && matches!(
                    &outcome,
                    Outcome::Finished {
                        guitar: Guitar::Silent | Guitar::Incomplete,
                        ..
                    } | Outcome::Deferred
                        | Outcome::OtherProcessBusy
                )
            {
                diagnostics::reason(
                    &trace,
                    &job,
                    ConnectionOutcome::RetryScheduled,
                    ConnectionReason::Rearmed,
                );
                bridge.trace_cause = Some(VerificationCause::Parent(trace.clone()));
            }
            bridge.complete_linux_poll(&job, outcome, &mut self.generation, now);
        }
    }

    #[cfg(all(
        feature = "usb",
        any(test, target_os = "linux", target_os = "macos", target_os = "windows")
    ))]
    fn schedule_companion_identity(&mut self, now: Instant) {
        use variax_companion::{Completed, Operation};
        let Some(key) = self
            .verified_paired_relay()
            .map(|attachment| attachment.key.clone())
        else {
            return;
        };
        let trace_root = self.trace_root.as_ref();
        let bridge = self
            .attachments
            .get_mut(&key.path)
            .and_then(|attachment| attachment.bridge.as_mut())
            .expect("current relay");
        for notice in bridge.companion.take_monitor_notices() {
            bridge.observe_monitor_notice(notice);
        }
        if bridge.suspended
            || bridge.driver_unbound
            || bridge.running.is_some()
            || !bridge.companion.owns(&key)
        {
            return;
        }
        let kind = match bridge.queued {
            Some(kind @ (JobKind::RefreshGuitar | JobKind::VerifyGuitarOnReturn)) => kind,
            Some(JobKind::DiscoverGuitar) if key.is_macos_attachment() => JobKind::DiscoverGuitar,
            Some(_) => return,
            None if !bridge.companion.defer_timed_identity()
                && bridge
                    .linux_guitar_watch
                    .deadline()
                    .is_some_and(|deadline| now >= deadline) =>
            {
                // A bound interface does not prove that the guitar is still
                // connected over VDI. Follow normally checks that presence;
                // once it has stopped, use a paced identity check instead.
                JobKind::PollLinuxGuitar
            }
            None => return,
        };
        let job = Job {
            attachment: key.clone(),
            kind,
        };
        #[cfg(test)]
        let Some(simulated) = self
            .source
            .inline_fixture()
            .and_then(|source| source.simulated_identity(&job))
        else {
            return;
        };
        #[cfg(not(test))]
        let operation_job = job.clone();
        let companion = Arc::clone(&bridge.companion);
        let cause = bridge.trace_cause.as_ref();
        let trace = VerificationCause::parent(cause, trace_root).map_or_else(
            || TraceOperation::begin(Endpoint::Variax),
            |root| root.child(Endpoint::Variax),
        );
        let cause = cause.cloned();
        let worker_trace = trace.clone();
        let trace_job = job.clone();
        let timed = kind.is_linux_poll();
        let operation = if timed {
            Operation::TimedCheck(
                diagnostics::timed_purpose(&job)
                    .unwrap_or(variax_workbench::session_log::TimedCheckPurpose::VariaxIdentity),
            )
        } else {
            Operation::Identity
        };
        let submitted = bridge.companion.submit(
            &key,
            None,
            operation,
            Arc::default(),
            Some(trace.clone()),
            move |rig, stop, cancelled| {
                let presence_gate = companion.presence_gate();
                let _presence_guard = if timed {
                    match presence_gate.as_ref().map(|gate| gate.try_read()) {
                        Some(Ok(guard)) => Some(guard),
                        Some(Err(_)) => {
                            return Completed {
                                cleanup_failed: false,
                                result: Outcome::Deferred,
                                retired_diagnostic: false,
                            };
                        }
                        None => None,
                    }
                } else {
                    None
                };
                VerificationCause::record_presence(cause.as_ref(), &worker_trace, &trace_job);
                diagnostics::started(&worker_trace, &trace_job);
                let outcome =
                    diagnostics::timed_check(&worker_trace, &trace_job, cancelled, || {
                        worker_trace.observe_device(|| {
                            #[cfg(all(target_os = "linux", not(test)))]
                            let outcome =
                                identity::identify_borrowed(rig, &operation_job, stop, cancelled);
                            #[cfg(all(target_os = "macos", not(test)))]
                            let outcome = {
                                let _ = stop;
                                identity::identify_borrowed(rig, &operation_job, cancelled)
                            };
                            #[cfg(all(target_os = "windows", not(test)))]
                            let outcome = {
                                let _ = stop;
                                identity::windows_variax_borrowed(rig, &operation_job, cancelled)
                            };
                            #[cfg(test)]
                            let outcome = {
                                let _ = (rig, stop);
                                if cancelled() {
                                    Outcome::Deferred
                                } else {
                                    simulated
                                }
                            };
                            outcome
                        })
                    });
                if !cancelled()
                    && let Outcome::Finished { guitar, .. } = &outcome
                {
                    match guitar {
                        Guitar::Silent
                            if trace_job.attachment.is_macos_attachment()
                                && kind == JobKind::PollLinuxGuitar =>
                        {
                            companion.retire_guitar_after_identity();
                        }
                        Guitar::Silent | Guitar::Incomplete => {
                            companion.withhold_guitar_verification();
                        }
                        Guitar::Unverified(_)
                        | Guitar::Unavailable(_)
                        | Guitar::CleanupFailed
                        | Guitar::DriverUnbound(_) => {
                            // Revoke queued work on the old key before publication.
                            companion.retire_guitar_after_identity();
                        }
                        Guitar::Verified(_) => {}
                    }
                }
                Completed {
                    cleanup_failed: kind != JobKind::PollLinuxBinding
                        && linux_guitar_watch::needs_cleanup(&outcome),
                    result: outcome,
                    retired_diagnostic: false,
                }
            },
        );
        match submitted {
            Ok(Some(result)) => {
                bridge.queued = None;
                bridge.running = Some(kind);
                bridge.trace_cause = None;
                bridge.companion_identity = Some((job, trace, result));
            }
            Ok(None) if timed => {
                diagnostics::reason(
                    &trace,
                    &job,
                    ConnectionOutcome::Busy,
                    ConnectionReason::TimedCheck,
                );
                let interval = if kind == JobKind::PollLinuxBinding {
                    LINUX_GUITAR_PRESENT_INTERVAL
                } else {
                    LINUX_GUITAR_ABSENT_INTERVAL
                };
                bridge.linux_guitar_watch.schedule(Some(now + interval));
            }
            Ok(None) => {}
            Err(_) => {
                bridge.queued = None;
                bridge.linux_guitar_watch.schedule(None);
            }
        }
    }

    #[cfg(all(
        feature = "usb",
        any(test, target_os = "linux", target_os = "macos", target_os = "windows")
    ))]
    #[cfg(test)]
    pub fn variax_companion_for_test(
        &self,
        key: &AttachmentKey,
    ) -> Arc<variax_companion::Dispatch> {
        let attachment = &self.attachments[&key.path];
        assert_eq!(&attachment.key, key);
        Arc::clone(&attachment.bridge.as_ref().unwrap().companion)
    }

    fn start_queued(&mut self, now: Instant) {
        #[cfg(all(feature = "usb", target_os = "macos", not(test)))]
        if self.start_mac_listener(now) {
            return;
        }
        #[cfg(all(
            feature = "usb",
            any(test, target_os = "linux", target_os = "macos", target_os = "windows")
        ))]
        if self.only_relay().is_some_and(|attachment| {
            attachment
                .bridge
                .as_ref()
                .is_some_and(|bridge| bridge.companion.owns(&attachment.key))
        }) {
            return;
        }
        if self.worker.is_some() {
            return;
        }
        let queued = self.attachments.values().find_map(|attachment| {
            if !attachment.open_candidate
                || (attachment.key.is_macos_attachment()
                    && self
                        .next_mac_identity
                        .is_some_and(|earliest| now < earliest))
            {
                return None;
            }
            let kind = attachment.bridge.as_ref()?.queued?;
            Some(Job {
                attachment: attachment.key.clone(),
                kind,
            })
        });
        let queued = queued.or_else(|| {
            self.attachments.values().find_map(|attachment| {
                if !attachment.key.standalone_variax || !attachment.open_candidate {
                    return None;
                }
                let bridge = attachment.bridge.as_ref()?;
                let deadline = bridge.linux_guitar_watch.deadline()?;
                (now >= deadline && !bridge.suspended).then(|| Job {
                    attachment: attachment.key.clone(),
                    kind: if bridge.guitar.is_some() && !bridge.guitar_verification_uncertain {
                        JobKind::PollLinuxBinding
                    } else {
                        JobKind::DiscoverGuitar
                    },
                })
            })
        });
        let passive = self.only_linux_relay().and_then(|attachment| {
            let bridge = attachment.bridge.as_ref()?;
            bridge.can_refresh().then_some((attachment, bridge))
        });
        let watch = passive.and_then(|(_, bridge)| {
            (bridge.pod == Some("3.01") && !bridge.driver_unbound)
                .then_some(&bridge.linux_guitar_watch)
        });
        let poll_deadline = watch.and_then(|watch| watch.deadline());
        #[cfg(all(feature = "usb", target_os = "linux", not(test)))]
        let watch = watch.cloned();
        let queued = queued.or_else(|| {
            let (attachment, bridge) = passive?;
            (now >= poll_deadline?).then(|| Job {
                attachment: attachment.key.clone(),
                kind: bridge.linux_poll_kind(
                    attachment
                        .key
                        .routes
                        .variax
                        .capabilities()
                        .kernel_driver_recovery,
                ),
            })
        });
        #[cfg(test)]
        let identify = self.identify.clone();
        #[cfg(not(test))]
        let identify = self.identify;
        let Some(identify) = identify else {
            #[cfg(test)]
            if let Some(job) = queued
                && let Some(outcome) = self
                    .source
                    .inline_fixture()
                    .and_then(|source| source.simulated_identity(&job))
            {
                self.note_identity_started(&job);
                if job.attachment.is_macos_attachment() {
                    self.next_mac_identity = Some(now + MAC_DISCOVERY_INTERVAL);
                }
                self.bridge_mut(&job.attachment)
                    .expect("queued bridge")
                    .queued = None;
                self.apply_outcome(job, outcome, now);
            }
            #[cfg(not(test))]
            let _ = queued;
            return;
        };
        let job = queued.or_else(|| {
            passive
                .filter(|(attachment, _)| {
                    attachment
                        .key
                        .routes
                        .podxt_listener
                        .capabilities()
                        .podxt_follow
                        .is_some()
                })
                .map(|(attachment, _)| Job {
                    attachment: attachment.key.clone(),
                    kind: JobKind::Listen,
                })
        });
        let Some(job) = job else { return };
        if job.attachment.is_macos_attachment() {
            self.next_mac_identity = Some(now + MAC_DISCOVERY_INTERVAL);
        }
        if job.kind != JobKind::Listen {
            self.note_identity_started(&job);
            let bridge = self.bridge_mut(&job.attachment).expect("queued bridge");
            bridge.queued = None;
            if job.kind != JobKind::Initial {
                bridge.waiting_for_other_process = false;
            }
            bridge.running = Some(job.kind);
        }
        #[cfg(all(feature = "usb", target_os = "linux", not(test)))]
        let verified_listener = (job.kind == JobKind::Listen)
            .then(|| &self.attachments[&job.attachment.path])
            .filter(|attachment| {
                attachment.bridge.as_ref().and_then(|bridge| bridge.pod) == Some("3.01")
            })
            .map(|attachment| {
                (
                    Arc::clone(&attachment.podxt_saves),
                    Arc::clone(&attachment.podxt_reply_pending),
                    Arc::clone(
                        &attachment
                            .bridge
                            .as_ref()
                            .expect("verified bridge")
                            .companion,
                    ),
                )
            });
        let trace = self.trace_identity(&job);
        if job.kind != JobKind::Listen
            && let Some(bridge) = self.bridge_mut(&job.attachment)
        {
            bridge.trace_cause = None;
        }
        #[cfg(all(feature = "usb", target_os = "linux", not(test)))]
        let launch_recovery = self.launch_recovery_permission(&job);
        #[cfg(all(not(test), not(all(feature = "usb", target_os = "linux"))))]
        let launch_recovery: Option<Arc<std::sync::atomic::AtomicBool>> = None;
        match Worker::start_traced(
            job.clone(),
            trace.clone(),
            move |job, cancel, trace, guitar, publish| {
                #[cfg(all(
                    not(test),
                    feature = "usb",
                    any(target_os = "linux", target_os = "macos", target_os = "windows")
                ))]
                if job.attachment.standalone_variax {
                    return identity::identify_standalone(job, cancel);
                }

                #[cfg(all(feature = "usb", target_os = "linux", not(test)))]
                if job.kind == JobKind::Listen {
                    return identity::listen(
                        job,
                        cancel,
                        verified_listener.as_ref(),
                        watch.as_deref(),
                        trace,
                    );
                }
                #[cfg(test)]
                {
                    let _ = guitar;
                    identify(job, cancel, trace, publish)
                }
                #[cfg(not(test))]
                identify(
                    job,
                    cancel,
                    guitar.or_else(|| (job.kind == JobKind::ReattachGuitarDriver).then_some(trace)),
                    trace,
                    publish,
                    launch_recovery.as_deref(),
                )
            },
        ) {
            Ok(worker) => self.worker = Some(worker),
            Err(error) if job.kind == JobKind::Listen => {
                eprintln!("PODxt Variax presence: could not start listener: {error}.");
            }
            Err(error) => self.apply_outcome_traced(
                job,
                Outcome::Finished {
                    pod_firmware: None,
                    guitar: Guitar::Unavailable(format!("Could not start identity: {error}.")),
                },
                now,
                &trace,
                None,
            ),
        }
    }

    fn rebuild_devices(&mut self, scan: Scan, profiles: &[DiscoveryProfile]) {
        let mut current = BTreeMap::new();
        for attachment in self.attachments.values() {
            let attached_id = Self::usb_id(&attachment.usb);
            let bridge = attachment.bridge.as_ref();
            for profile in profiles {
                let info = profile.family.info();
                let mut key = DeviceKey {
                    attachment: attachment.key.clone(),
                    family_id: info.id,
                    linked_generation: None,
                };
                let mac = attachment.key.is_macos_attachment();
                let (support, status, warning, pod_warning, refresh) = match profile.discovery {
                    DeviceDiscovery::Automatic(id)
                        if id == attached_id && key.attachment.standalone_variax =>
                    {
                        let bridge = bridge.expect("automatic attachment");
                        key.linked_generation = bridge.guitar.map(|(generation, _)| generation);
                        let support = if bridge.suspended {
                            DeviceSupport::GuitarControlBlocked
                        } else if !attachment.open_candidate || bridge.guitar_verification_uncertain
                        {
                            DeviceSupport::PresenceUncertain
                        } else if let Some((_, identity)) = bridge.guitar {
                            match identity {
                                GuitarIdentity::Verified(firmware) => {
                                    DeviceSupport::Verified(firmware)
                                }
                                GuitarIdentity::Unverified(notice) => {
                                    DeviceSupport::UnverifiedGuitarFirmware(notice)
                                }
                            }
                        } else if bridge.pending() {
                            DeviceSupport::IdentityPending
                        } else {
                            DeviceSupport::UsbOnly
                        };
                        (support, Some(bridge.status.clone()), None, None, false)
                    }
                    DeviceDiscovery::Automatic(id) if id == attached_id => {
                        let bridge = bridge.expect("automatic attachment");
                        let support = match bridge.pod {
                            Some(firmware) => DeviceSupport::Verified(firmware),
                            None if bridge
                                .pod_starting_since
                                .is_some_and(|since| since.elapsed() < Duration::from_secs(60)) =>
                            {
                                DeviceSupport::IdentityPending
                            }
                            None if bridge.pending()
                                && !bridge.mac_pod_silent
                                && !bridge.podxt_identity_busy() =>
                            {
                                DeviceSupport::IdentityPending
                            }
                            None => DeviceSupport::UsbOnly,
                        };
                        if !attachment.open_candidate {
                            (
                                if bridge.pod.is_some() {
                                    DeviceSupport::PresenceUncertain
                                } else {
                                    DeviceSupport::UsbOnly
                                },
                                if mac {
                                    Some(bridge.label_with_status(
                                        attachment.readiness_reason.as_deref(),
                                        true,
                                    ))
                                } else {
                                    attachment.readiness_reason.clone()
                                },
                                None,
                                None,
                                false,
                            )
                        } else {
                            (
                                support,
                                (!bridge.optional_guitar_unseen()).then(|| {
                                    attachment
                                        .readiness_reason
                                        .as_ref()
                                        .filter(|_| !attachment.identity_started)
                                        .cloned()
                                        .unwrap_or_else(|| {
                                            if !mac && bridge.pod.is_none() && bridge.pending() {
                                                "Checking PODxt Live identity…".into()
                                            } else if !mac && bridge.pod.is_none() {
                                                bridge.status.clone()
                                            } else {
                                                bridge.label_with_status(None, mac)
                                            }
                                        })
                                }),
                                bridge.firmware_warning,
                                bridge.pod_warning,
                                bridge.can_retry_guitar(mac),
                            )
                        }
                    }
                    DeviceDiscovery::Manual(id)
                        if (matches!(scan, Scan::Confirmed) || self.known.contains_key(&key))
                            && id == attached_id =>
                    {
                        (DeviceSupport::FileEditingOnly, None, None, None, false)
                    }
                    DeviceDiscovery::ViaBridge(id) if id == attached_id => {
                        let Some(bridge) = bridge else {
                            continue;
                        };
                        let Some((generation, identity)) = bridge.guitar else {
                            continue;
                        };
                        key.linked_generation = Some(generation);
                        let (support, refresh) = match identity {
                            _ if bridge.suspended || bridge.driver_unbound => {
                                (DeviceSupport::GuitarControlBlocked, false)
                            }
                            _ if !attachment.open_candidate
                                || bridge.guitar_verification_uncertain =>
                            {
                                (DeviceSupport::PresenceUncertain, false)
                            }
                            GuitarIdentity::Verified(firmware) if bridge.checking_guitar() => {
                                (DeviceSupport::Refreshing(firmware), false)
                            }
                            GuitarIdentity::Verified(firmware) => {
                                (DeviceSupport::Verified(firmware), bridge.can_refresh())
                            }
                            GuitarIdentity::Unverified(notice) => {
                                (DeviceSupport::UnverifiedGuitarFirmware(notice), false)
                            }
                        };
                        (
                            support,
                            attachment.open_candidate.then(|| bridge.label()),
                            None,
                            None,
                            refresh,
                        )
                    }
                    _ => continue,
                };
                current.insert(
                    key.clone(),
                    DetectedDevice {
                        key,
                        #[cfg(feature = "usb")]
                        podxt_reply_pending: Arc::clone(&attachment.podxt_reply_pending),
                        #[cfg(feature = "usb")]
                        podxt_saves: Arc::clone(&attachment.podxt_saves),
                        #[cfg(all(
                            feature = "usb",
                            any(
                                test,
                                target_os = "linux",
                                target_os = "macos",
                                target_os = "windows"
                            )
                        ))]
                        variax_companion: bridge
                            .filter(|bridge| {
                                !attachment.key.standalone_variax
                                    && (!mac || mac_companion_eligible(attachment, bridge))
                            })
                            .map(|bridge| Arc::clone(&bridge.companion)),
                        #[cfg(feature = "usb")]
                        podxt_program: (info.id == "podxt" && attachment.open_candidate)
                            .then(|| bridge.and_then(|bridge| bridge.podxt_program))
                            .flatten(),
                        model: match support {
                            DeviceSupport::UnverifiedGuitarFirmware(notice)
                                if notice.read_only_profile() =>
                            {
                                "Variax 500"
                            }
                            _ if attachment.key.standalone_variax => "Variax USB Interface",
                            _ => info.title,
                        },
                        support,
                        guitar_status: status,
                        mac_identity_details: (mac && !attachment.key.standalone_variax).then(
                            || {
                                let (path, address) = &attachment.observed_coordinates;
                                let interfaces_published = attachment.open_candidate
                                    && attachment.readiness_reason.as_deref()
                                        != Some(MAC_USB_PREPARING);
                                variax_workbench::shell_inspection::podxt_usb_details(
                                    path.as_deref(),
                                    *address,
                                    interfaces_published,
                                    attachment.readiness_reason.as_deref(),
                                    bridge.and_then(|bridge| bridge.pod),
                                )
                            },
                        ),
                        guitar_warning: warning,
                        pod_warning,
                        refresh_guitar: refresh,
                        show_guitar_retry: info.id == "podxt"
                            && attachment.open_candidate
                            && bridge.is_some_and(Bridge::show_guitar_retry),
                        retry_podxt_identity: info.id == "podxt"
                            && attachment.open_candidate
                            && attachment.identity_started
                            && bridge.is_some_and(|bridge| {
                                bridge.pod.is_none()
                                    && !bridge.suspended
                                    && bridge.pod_warning.is_none()
                                    && bridge.pod_starting_since.is_none_or(|since| {
                                        since.elapsed() >= Duration::from_secs(60)
                                    })
                                    && (bridge.mac_pod_silent
                                        || bridge.podxt_identity_busy()
                                        || !bridge.pending())
                            }),
                        podxt_identity_busy: info.id == "podxt"
                            && attachment.open_candidate
                            && bridge.is_some_and(Bridge::podxt_identity_busy),
                        podxt_still_starting: info.id == "podxt"
                            && bridge.is_some_and(|bridge| {
                                bridge
                                    .pod_starting_since
                                    .is_some_and(|since| since.elapsed() >= Duration::from_secs(60))
                            }),
                        #[cfg(feature = "usb")]
                        podxt_identity_in_progress: info.id == "podxt"
                            && bridge.is_some_and(Bridge::checking_guitar),
                    },
                );
            }
        }
        #[cfg(all(
            feature = "usb",
            any(test, target_os = "linux", target_os = "macos", target_os = "windows")
        ))]
        for attachment in self.attachments.values() {
            if let Some(bridge) = &attachment.bridge {
                let linked = current.values().find_map(|device| {
                    if device.key.attachment != attachment.key || device.key.family_id != "variax" {
                        return None;
                    }
                    let variax_500 = match device.support {
                        DeviceSupport::Verified(_) | DeviceSupport::Refreshing(_) => false,
                        DeviceSupport::UnverifiedGuitarFirmware(notice)
                            if notice.variax_500_live_edit_allowed()
                                || notice.variax_500_string_volume_allowed()
                                || notice.variax_500_editor_library_allowed() =>
                        {
                            true
                        }
                        _ => return None,
                    };
                    Some((device.key.clone(), variax_500))
                });
                bridge.companion.register_editor(linked);
            }
        }
        self.known = current;
    }
}

impl DetectionService {
    pub(super) fn defer_release_on_exit(&mut self) {
        if let Some(worker) = self.stop_for_drop() {
            super::worker_release::defer(worker);
        }
    }

    fn stop_for_drop(&mut self) -> Option<Worker> {
        let worker = self.worker.take()?;
        worker.cancel();
        #[cfg(all(feature = "usb", target_os = "macos", not(test)))]
        if is_mac_listener(&worker) && !worker.finished() {
            diagnostics::reason(
                &worker.trace,
                &worker.job,
                ConnectionOutcome::Unavailable,
                ConnectionReason::ApplicationQuit,
            );
            return None;
        }
        Some(worker)
    }
}

impl Drop for DetectionService {
    fn drop(&mut self) {
        if let Some(worker) = self.stop_for_drop() {
            worker.finish();
        }
    }
}

impl super::worker_release::ClosingWorker for Worker {
    fn is_finished(&self) -> bool {
        self.finished()
    }

    fn join(self: Box<Self>) {
        self.finish();
    }
}

#[cfg(all(
    feature = "usb",
    any(test, target_os = "linux", target_os = "macos", target_os = "windows")
))]
fn mac_companion_eligible(attachment: &Attachment, bridge: &Bridge) -> bool {
    attachment.open_candidate
        && bridge.pod == Some("3.01")
        && !bridge.suspended
        && bridge.mac_pairing_error.is_none()
        && (!cfg!(test) || bridge.companion.owns(&attachment.key))
}

#[cfg(all(feature = "usb", target_os = "macos", not(test)))]
fn is_mac_listener(worker: &Worker) -> bool {
    worker.job.kind == JobKind::Listen && worker.job.attachment.is_macos_attachment()
}

#[cfg(test)]
mod tests;
