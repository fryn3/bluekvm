//! Advertise a BLE keyboard and mouse to macOS using HID over GATT on Windows.
//!
//! Windows exposes the GATT peripheral role used here. The Linux implementation uses Classic Bluetooth HID
//! sockets.
//!
//! The Mac initiates connections. Send input only to the paired subscriber.
//!
//! The BLE worker publishes and monitors the service. A separate worker drains queued reports to avoid blocking
//! the UI.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use windows::Devices::Bluetooth::GenericAttributeProfile::{
    GattCharacteristicProperties as Props, GattCommunicationStatus, GattLocalCharacteristic,
    GattLocalCharacteristicParameters, GattLocalDescriptorParameters, GattProtectionLevel, GattReadRequestedEventArgs,
    GattServiceProvider, GattServiceProviderAdvertisementStatus as AdStatus,
    GattServiceProviderAdvertisementStatusChangedEventArgs, GattServiceProviderAdvertisingParameters,
    GattSubscribedClient, GattWriteOption, GattWriteRequestedEventArgs,
};
use windows::Devices::Bluetooth::{
    BluetoothAdapter, BluetoothConnectionStatus, BluetoothDevice, BluetoothError, BluetoothLEDevice,
    BluetoothLEPreferredConnectionParameters, BluetoothLEPreferredConnectionParametersRequest, BluetoothMajorClass,
};
use windows::Devices::Enumeration::{DeviceInformation, DeviceInformationUpdate, DeviceWatcher};
use windows::Devices::Radios::{self as radios, RadioAccessStatus, RadioState};
use windows::Foundation::TypedEventHandler;
use windows::Storage::Streams::{DataReader, DataWriter, IBuffer};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
use windows::core::{GUID, HSTRING, IInspectable, Ref};

use crate::hid::{self, Report};
use crate::link::{Link, LinkState, Pairing, Radio, Status, Unpaired, Why};
use crate::win::error_text as text;

type Result<T> = windows::core::Result<T>;

const HID_SERVICE: u16 = 0x1812;
const HID_INFORMATION: u16 = 0x2A4A;
const REPORT_MAP: u16 = 0x2A4B;
const HID_CONTROL_POINT: u16 = 0x2A4C;
const REPORT: u16 = 0x2A4D;
const PROTOCOL_MODE: u16 = 0x2A4E;
const REPORT_REFERENCE: u16 = 0x2908;
/// Report Reference type.
const INPUT: u8 = 1;
const OUTPUT: u8 = 2;
const FEATURE: u8 = 3;
/// HID 1.11, unspecified country, normally connectable while advertising.
const HID_INFO: [u8; 4] = [0x11, 0x01, 0x00, 0x02];
const REPORT_PROTOCOL: [u8; 1] = [0x01];
/// Duration threshold for immediate BLE disconnects.
const SHORT_LINK: Duration = Duration::from_secs(2);
/// Poll for disconnects that Windows can miss.
const WATCH_INTERVAL: Duration = Duration::from_secs(1);
/// Retry delivery to avoid leaving a key pressed.
const NOTIFY_ATTEMPTS: u32 = 4;
/// Interval between report delivery summaries.
const STATS_INTERVAL: Duration = Duration::from_secs(10);
/// Backoff after a Bluetooth error.
const RESTART_DELAY: Duration = Duration::from_secs(3);
/// Consecutive short links indicating that the Mac no longer recognizes the service.
const SHORT_LINKS: u32 = 3;

/// Expand a 16-bit Bluetooth UUID using the standard base UUID.
fn uuid(short: u16) -> GUID {
    GUID::from_u128((short as u128) << 96 | 0x0000_1000_8000_0080_5f9b_34fb)
}

fn buffer(data: &[u8]) -> Result<IBuffer> {
    let writer = DataWriter::new()?;
    writer.WriteBytes(data)?;
    writer.DetachBuffer()
}

fn bytes(buffer: &IBuffer) -> Result<Vec<u8>> {
    let reader = DataReader::FromBuffer(buffer)?;
    let mut data = vec![0; reader.UnconsumedBufferLength()? as usize];
    reader.ReadBytes(&mut data)?;
    Ok(data)
}

/// Extract the remote address from a Windows Bluetooth LE device ID.
fn address(device_id: &str) -> &str {
    device_id.rsplit('-').next().unwrap_or(device_id)
}

fn hex_address(value: u64) -> String {
    let hex = format!("{value:012x}");
    (0..12).step_by(2).map(|i| &hex[i..i + 2]).collect::<Vec<_>>().join(":")
}

fn ad_status(s: AdStatus) -> &'static str {
    match s {
        AdStatus::Created => "Created",
        AdStatus::Stopped => "Stopped",
        AdStatus::Started => "Started",
        AdStatus::Aborted => "Aborted",
        AdStatus::StartedWithoutAllAdvertisementData => "StartedWithoutAllAdvertisementData",
        _ => "?",
    }
}

fn bt_error(e: BluetoothError) -> String {
    let names = [
        "Success",
        "RadioNotAvailable",
        "ResourceInUse",
        "DeviceNotConnected",
        "OtherError",
        "DisabledByPolicy",
        "NotSupported",
        "DisabledByUser",
        "ConsentRequired",
        "TransportNotSupported",
    ];
    names.get(e.0 as usize).map_or_else(|| format!("error {}", e.0), |n| n.to_string())
}

// Windows radio and pairing state

/// Log the adapter's capabilities once per launch.
fn describe_adapter(adapter: &BluetoothAdapter) {
    static DONE: AtomicBool = AtomicBool::new(false);
    if DONE.swap(true, Ordering::AcqRel) {
        return;
    }
    let flag = |v: Result<bool>| v.map_or("?".to_string(), |v| v.to_string());
    let abilities = [
        ("is_classic_supported", flag(adapter.IsClassicSupported())),
        ("is_low_energy_supported", flag(adapter.IsLowEnergySupported())),
        ("is_peripheral_role_supported", flag(adapter.IsPeripheralRoleSupported())),
        ("is_central_role_supported", flag(adapter.IsCentralRoleSupported())),
        ("are_low_energy_secure_connections_supported", flag(adapter.AreLowEnergySecureConnectionsSupported())),
        ("are_classic_secure_connections_supported", flag(adapter.AreClassicSecureConnectionsSupported())),
        ("is_extended_advertising_supported", flag(adapter.IsExtendedAdvertisingSupported())),
        ("is_advertisement_offload_supported", flag(adapter.IsAdvertisementOffloadSupported())),
    ];
    log::info!(
        "Bluetooth adapter {}: {}, up to {} advertising bytes",
        adapter.BluetoothAddress().map(hex_address).unwrap_or_default(),
        abilities.iter().map(|(n, v)| format!("{n}={v}")).collect::<Vec<_>>().join(", "),
        adapter.MaxAdvertisementDataLength().map_or("?".to_string(), |n| n.to_string())
    );
}

/// Return the current reason the adapter cannot host a BLE keyboard.
fn adapter_problem() -> Result<Option<LinkState>> {
    let adapter = match BluetoothAdapter::GetDefaultAsync()?.join() {
        Ok(adapter) => adapter,
        // An empty successful response means no adapter.
        Err(e) if e.code().is_ok() => return Ok(Some(LinkState::NoAdapter)),
        Err(e) => return Err(e),
    };
    describe_adapter(&adapter);
    if !adapter.IsPeripheralRoleSupported()? {
        return Ok(Some(LinkState::Unsupported));
    }
    if let Ok(radio) = adapter.GetRadioAsync()?.join()
        && let Some(off) = radio_off(&radio)?
    {
        return Ok(Some(LinkState::BluetoothOff(off)));
    }
    Ok(None)
}

/// Classify a disabled radio or return None if enabled.
fn radio_off(radio: &radios::Radio) -> Result<Option<Radio>> {
    Ok(match radio.State()? {
        RadioState::On => None,
        // A physical switch must be enabled manually.
        RadioState::Disabled => Some(Radio::Switch),
        _ => Some(Radio::Off),
    })
}

/// Request radio power through the Windows Radio API.
fn power_on() -> std::result::Result<(), Radio> {
    let result = (|| -> Result<std::result::Result<(), Radio>> {
        let access = radios::Radio::RequestAccessAsync()?.join()?;
        if access != RadioAccessStatus::Allowed {
            log::warn!("Windows denied Bluetooth access. RequestAccessAsync: {}", access.0);
            return Ok(Err(Radio::Denied));
        }
        let radio = BluetoothAdapter::GetDefaultAsync()?.join()?.GetRadioAsync()?.join()?;
        if radio.State()? == RadioState::Disabled {
            return Ok(Err(Radio::Switch));
        }
        let status = radio.SetStateAsync(RadioState::On)?.join()?;
        if status != RadioAccessStatus::Allowed {
            log::warn!("Windows could not enable Bluetooth. SetStateAsync: {}", status.0);
            return Ok(Err(Radio::Denied));
        }
        Ok(Ok(()))
    })();
    result.unwrap_or_else(|e| {
        log::warn!("failed to enable Bluetooth: {}", text(&e));
        Err(Radio::Denied)
    })
}

/// Remove a device as in Windows Bluetooth settings and report the outcome.
fn unpair(device: &DeviceInformation) -> String {
    let result = device.Pairing().and_then(|p| p.UnpairAsync()).and_then(|op| op.join()).and_then(|r| r.Status());
    match result {
        Ok(s) => ["Unpaired", "AlreadyUnpaired", "OperationAlreadyInProgress", "AccessDenied", "Failed"]
            .get(s.0 as usize)
            .map_or_else(|| s.0.to_string(), |n| n.to_string()),
        Err(e) => text(&e),
    }
}

fn unpaired(result: &str) -> bool {
    matches!(result, "Unpaired" | "AlreadyUnpaired")
}

/// Computers paired over BR/EDR, indexed by device ID.
///
/// A Mac can choose the computer profile while Windows Bluetooth settings are open.
fn paired_computers() -> Result<HashMap<String, BluetoothDevice>> {
    let found =
        DeviceInformation::FindAllAsyncAqsFilter(&BluetoothDevice::GetDeviceSelectorFromPairingState(true)?)?.join()?;
    let mut computers = HashMap::new();
    for i in 0..found.Size()? {
        let id = found.GetAt(i)?.Id()?;
        if let Ok(device) = BluetoothDevice::FromIdAsync(&id)?.join()
            && device.ClassOfDevice()?.MajorClass()? == BluetoothMajorClass::Computer
        {
            computers.insert(id.to_string(), device);
        }
    }
    Ok(computers)
}

/// Check the LE bond separately. A successful LE pairing can also establish a Classic bond.
fn le_paired(address: u64) -> bool {
    BluetoothLEDevice::FromBluetoothAddressAsync(address)
        .and_then(|op| op.join())
        .and_then(|d| d.DeviceInformation())
        .and_then(|i| i.Pairing())
        .and_then(|p| p.IsPaired())
        .unwrap_or(false)
}

fn is_paired(info: Result<DeviceInformation>) -> bool {
    info.and_then(|i| i.Pairing()).and_then(|p| p.IsPaired()).unwrap_or(false)
}

/// Track pairing and connection events for both Bluetooth transports.
///
/// Distinguish the LE keyboard service from an ordinary computer connection.
struct DeviceLog {
    state: Arc<Mutex<Seen>>,
    watchers: Vec<DeviceWatcher>,
}

#[derive(Default)]
struct Seen {
    /// Retain names for removal events.
    names: HashMap<String, String>,
    /// Count short BLE connections per device.
    short_links: HashMap<String, u32>,
    /// Track when each transport, state and device combination appeared.
    since: HashMap<(&'static str, &'static str, String), Instant>,
}

impl Seen {
    fn name(&self, id: &str) -> String {
        format!("{} ({})", self.names.get(id).map_or("?", String::as_str), address(id))
    }
}

impl DeviceLog {
    fn start() -> Result<DeviceLog> {
        let state = Arc::new(Mutex::new(Seen::default()));
        let connected = BluetoothConnectionStatus::Connected;
        let selectors = [
            ("BLE", "paired", BluetoothLEDevice::GetDeviceSelectorFromPairingState(true)?),
            ("BLE", "connected", BluetoothLEDevice::GetDeviceSelectorFromConnectionStatus(connected)?),
            ("Classic Bluetooth", "paired", BluetoothDevice::GetDeviceSelectorFromPairingState(true)?),
            ("Classic Bluetooth", "connected", BluetoothDevice::GetDeviceSelectorFromConnectionStatus(connected)?),
        ];
        let mut watchers = Vec::new();
        for (transport, what, aqs) in selectors {
            let watcher = DeviceInformation::CreateWatcherAqsFilter(&aqs)?;
            let s = state.clone();
            watcher.Added(&TypedEventHandler::new(move |_, info: Ref<DeviceInformation>| {
                let info = info.ok()?;
                let id = info.Id()?.to_string();
                let mut seen = s.lock().unwrap();
                seen.names.insert(id.clone(), info.Name().map(|n| n.to_string()).unwrap_or_else(|_| "?".into()));
                seen.since.insert((transport, what, id.clone()), Instant::now());
                log::info!("{transport}: {what}: {}", seen.name(&id));
                Ok(())
            }))?;
            // Subscribe to updates so Windows delivers removals reliably.
            watcher.Updated(&TypedEventHandler::new(|_, _: Ref<DeviceInformationUpdate>| Ok(())))?;
            let s = state.clone();
            watcher.Removed(&TypedEventHandler::new(move |_, update: Ref<DeviceInformationUpdate>| {
                let id = update.ok()?.Id()?.to_string();
                let mut seen = s.lock().unwrap();
                // Report connection duration to locate early failures.
                let held = seen.since.remove(&(transport, what, id.clone())).map(|t| t.elapsed());
                if (transport, what) == ("BLE", "connected") && held.is_some_and(|h| h < SHORT_LINK) {
                    *seen.short_links.entry(id.clone()).or_insert(0) += 1;
                }
                let note = held.map(|h| format!(" — lasted {:.2} s", h.as_secs_f64())).unwrap_or_default();
                log::info!("{transport}: no longer {what}: {}{note}", seen.name(&id));
                Ok(())
            }))?;
            watcher.Start()?;
            watchers.push(watcher);
        }
        log::info!("watching BLE and Classic Bluetooth pairing and connection events");
        Ok(DeviceLog { state, watchers })
    }

    fn short_links(&self, id: &str) -> u32 {
        self.state.lock().unwrap().short_links.get(id).copied().unwrap_or(0)
    }
}

impl Drop for DeviceLog {
    fn drop(&mut self) {
        for watcher in &self.watchers {
            let _ = watcher.Stop(); // Already stopped.
        }
    }
}

/// Windows connection state and negotiated packet interval.
struct Host {
    device: BluetoothLEDevice,
    name: String,
    paired: bool,
    /// Keep the request object alive for the desired interval.
    speed_request: Option<BluetoothLEPreferredConnectionParametersRequest>,
    watching: bool,
}

impl Host {
    fn find(device_id: &str) -> Option<Host> {
        match BluetoothLEDevice::FromIdAsync(&HSTRING::from(device_id)).and_then(|op| op.join()) {
            Ok(device) => {
                // Windows may have no name for the paired Mac.
                let name = device.Name().map(|n| n.to_string()).unwrap_or_default();
                let name = if name.is_empty() { "Mac".into() } else { name };
                let paired = is_paired(device.DeviceInformation());
                Some(Host { device, name, paired, speed_request: None, watching: false })
            }
            Err(e) => {
                log::debug!("device {device_id}: {}", text(&e));
                None
            }
        }
    }

    fn link_up(&self) -> bool {
        self.device.ConnectionStatus().is_ok_and(|s| s == BluetoothConnectionStatus::Connected)
    }

    /// Check the Windows pairing protection level.
    fn describe_bond(&self) -> String {
        let pairing = self.device.DeviceInformation().and_then(|i| i.Pairing());
        let level = pairing.as_ref().ok().and_then(|p| p.ProtectionLevel().ok()).map_or("?", |l| {
            ["Default", "None", "Encryption", "EncryptionAndAuthentication"].get(l.0 as usize).copied().unwrap_or("?")
        });
        let secure = self.device.WasSecureConnectionUsedForPairing().map_or("?".to_string(), |s| s.to_string());
        format!(
            "paired: {}, protection {level}, LE Secure Connections: {secure}",
            pairing.and_then(|p| p.IsPaired()).map_or("?".to_string(), |p| p.to_string())
        )
    }

    /// Look up the same Mac's Classic pairing if present.
    fn classic(&self) -> Option<BluetoothDevice> {
        let address = self.device.BluetoothAddress().ok()?;
        let device = BluetoothDevice::FromBluetoothAddressAsync(address).and_then(|op| op.join()).ok()?;
        is_paired(device.DeviceInformation()).then_some(device)
    }

    /// Request a shorter connection interval for interactive input.
    fn speed_up(&mut self) {
        if !self.watching {
            self.watching = true;
            let changed = TypedEventHandler::new(|device: Ref<BluetoothLEDevice>, _: Ref<IInspectable>| {
                log::info!("Mac: {}", describe_link(device.ok()?));
                Ok(())
            });
            if let Err(e) = self.device.ConnectionParametersChanged(&changed) {
                log::debug!("Windows did not report connection parameters: {}", text(&e));
            }
        }
        let request = BluetoothLEPreferredConnectionParameters::ThroughputOptimized()
            .and_then(|p| self.device.RequestPreferredConnectionParameters(&p));
        match request {
            Ok(request) => {
                let status = request.Status().map_or(-1, |s| s.0);
                let name = ["Unspecified", "Success", "DeviceNotAvailable", "AccessDenied"].get(status as usize);
                log::info!("requesting shorter connection interval: {}", name.copied().unwrap_or("?"));
                self.speed_request = Some(request);
            }
            Err(e) => log::info!("connection interval request failed: {}", text(&e)),
        }
    }
}

fn describe_link(device: &BluetoothLEDevice) -> String {
    match device.GetConnectionParameters() {
        Ok(p) => format!(
            "connection interval {} ms, peripheral latency {} intervals",
            p.ConnectionInterval().map_or(0.0, |i| i as f64 * 1.25),
            p.ConnectionLatency().unwrap_or(0)
        ),
        Err(_) => "connection parameters unknown".into(),
    }
}

// HID service

/// Characteristic UUID with optional report ID and type.
type Key = (u16, Option<(u8, u8)>);
/// Current characteristic values read by the host.
type Values = Arc<Mutex<HashMap<Key, Vec<u8>>>>;

/// Published report map, keyboard and pointer reports, and physical keyboard layout.
///
/// Omit the report ID from GATT values. Report Reference identifies each report.
struct Service {
    provider: GattServiceProvider,
    /// Map each input ID to its characteristic.
    inputs: Vec<(u8, GattLocalCharacteristic)>,
    values: Values,
}

fn report_name(key: Key) -> String {
    match key {
        (_, Some((hid::KEYBOARD_ID, INPUT))) => "keyboard report".into(),
        (_, Some((hid::MOUSE_ID, INPUT))) => "mouse report".into(),
        (_, Some((hid::KEYBOARD_ID, OUTPUT))) => "keyboard LEDs".into(),
        (_, Some((hid::KEYBOARD_ID, FEATURE))) => "keyboard type".into(),
        (HID_CONTROL_POINT, None) => "HID Control Point".into(),
        (PROTOCOL_MODE, None) => "Protocol Mode".into(),
        (short, _) => format!("{short:#06x}"),
    }
}

/// Only the paired Mac may read the current pressed-key state.
type MayRead = Arc<dyn Fn(&str) -> bool + Send + Sync>;

impl Service {
    fn publish(keyboard_type: &str, may_read: MayRead, on_change: Arc<dyn Fn() + Send + Sync>) -> Result<Service> {
        let created = GattServiceProvider::CreateAsync(uuid(HID_SERVICE))?.join()?;
        let error = created.Error()?;
        if error != BluetoothError::Success {
            return Err(windows::core::Error::new(
                windows::Win32::Foundation::E_FAIL,
                format!("Windows could not publish the HID service: {}", bt_error(error)),
            ));
        }
        let mut service = Service {
            provider: created.ServiceProvider()?,
            inputs: Vec::new(),
            values: Arc::new(Mutex::new(HashMap::new())),
        };
        let plain = GattProtectionLevel::Plain;
        let encrypted = GattProtectionLevel::EncryptionRequired;
        let add = |s: &mut Service, short, props, value: &[u8], protection, report| {
            s.add(short, props, value, protection, report, &may_read, &on_change)
        };
        add(&mut service, HID_INFORMATION, Props::Read, &HID_INFO, plain, None)?;
        add(&mut service, REPORT_MAP, Props::Read, hid::REPORT_DESCRIPTOR, encrypted, None)?;
        add(&mut service, HID_CONTROL_POINT, Props::WriteWithoutResponse, &[0], encrypted, None)?;
        add(&mut service, PROTOCOL_MODE, Props::Read | Props::WriteWithoutResponse, &REPORT_PROTOCOL, encrypted, None)?;
        for id in [hid::KEYBOARD_ID, hid::MOUSE_ID] {
            let idle = hid::idle_report(id).unwrap_or_else(|| hid::KeyboardState::default().report());
            let char = add(
                &mut service,
                REPORT,
                Props::Read | Props::Notify,
                &idle.as_bytes()[1..],
                encrypted,
                Some((id, INPUT)),
            )?;
            service.inputs.push((id, char));
        }
        // Keyboard LEDs, including Caps Lock.
        let leds = Props::Read | Props::Write | Props::WriteWithoutResponse;
        add(&mut service, REPORT, leds, &[0], encrypted, Some((hid::KEYBOARD_ID, OUTPUT)))?;
        let layout = hid::feature_report(hid::KEYBOARD_ID, keyboard_type).unwrap_or_else(|| vec![hid::KEYBOARD_ID, 1]);
        let feature = Some((hid::KEYBOARD_ID, FEATURE));
        add(&mut service, REPORT, Props::Read | Props::Write, &layout[1..], encrypted, feature)?;
        service.provider.AdvertisementStatusChanged(&TypedEventHandler::new(
            |_, args: Ref<GattServiceProviderAdvertisementStatusChangedEventArgs>| {
                let args = args.ok()?;
                log::info!("advertising: {} ({})", ad_status(args.Status()?), bt_error(args.Error()?));
                Ok(())
            },
        ))?;
        Ok(service)
    }

    #[allow(clippy::too_many_arguments)]
    fn add(
        &mut self,
        short: u16,
        props: Props,
        value: &[u8],
        protection: GattProtectionLevel,
        report: Option<(u8, u8)>,
        may_read: &MayRead,
        on_change: &Arc<dyn Fn() + Send + Sync>,
    ) -> Result<GattLocalCharacteristic> {
        let params = GattLocalCharacteristicParameters::new()?;
        params.SetCharacteristicProperties(props)?;
        params.SetReadProtectionLevel(protection)?;
        params.SetWriteProtectionLevel(protection)?;
        let has = |p: Props| props.0 & p.0 != 0;
        let writable = has(Props::Write) || has(Props::WriteWithoutResponse);
        let fixed = !writable && !has(Props::Notify);
        if fixed {
            params.SetStaticValue(&buffer(value)?)?; // Windows serves constant values directly.
        }
        let created = self.provider.Service()?.CreateCharacteristicAsync(uuid(short), &params)?.join()?;
        let error = created.Error()?;
        if error != BluetoothError::Success {
            return Err(windows::core::Error::new(
                windows::Win32::Foundation::E_FAIL,
                format!("characteristic {short:#06x}: {}", bt_error(error)),
            ));
        }
        let char = created.Characteristic()?;
        let key: Key = (short, report);
        if !fixed {
            self.values.lock().unwrap().insert(key, value.to_vec());
            let (values, may_read) = (self.values.clone(), may_read.clone());
            char.ReadRequested(&TypedEventHandler::new(move |_, args: Ref<GattReadRequestedEventArgs>| {
                if let Err(e) = serve_read(args.ok()?, key, values.clone(), may_read.clone()) {
                    log::warn!("GATT response to Mac: {}", text(&e));
                }
                Ok(())
            }))?;
            if writable {
                let values = self.values.clone();
                char.WriteRequested(&TypedEventHandler::new(move |_, args: Ref<GattWriteRequestedEventArgs>| {
                    if let Err(e) = serve_write(args.ok()?, key, values.clone()) {
                        log::warn!("GATT response to Mac: {}", text(&e));
                    }
                    Ok(())
                }))?;
            }
        }
        if has(Props::Notify) {
            let on_change = on_change.clone();
            char.SubscribedClientsChanged(&TypedEventHandler::new(
                move |char: Ref<GattLocalCharacteristic>, _: Ref<IInspectable>| {
                    // Input report subscription changed.
                    let clients = char.ok()?.SubscribedClients()?;
                    let mut names = Vec::new();
                    for i in 0..clients.Size()? {
                        let session = clients.GetAt(i)?.Session()?;
                        let id = session.DeviceId()?.Id()?.to_string();
                        names.push(format!("{} (PDU {})", address(&id), session.MaxPduSize().unwrap_or(0)));
                    }
                    let names = if names.is_empty() { "none".into() } else { names.join(", ") };
                    log::info!("subscribers to {}: {names}", report_name(key));
                    on_change();
                    Ok(())
                },
            ))?;
        }
        if let Some((id, kind)) = report {
            let dparams = GattLocalDescriptorParameters::new()?;
            dparams.SetReadProtectionLevel(protection)?;
            dparams.SetStaticValue(&buffer(&[id, kind])?)?;
            let created = char.CreateDescriptorAsync(uuid(REPORT_REFERENCE), &dparams)?.join()?;
            let error = created.Error()?;
            if error != BluetoothError::Success {
                return Err(windows::core::Error::new(
                    windows::Win32::Foundation::E_FAIL,
                    format!("Report Reference {report:?}: {}", bt_error(error)),
                ));
            }
        }
        Ok(char)
    }

    /// Windows device IDs subscribed to input reports.
    fn subscribers(&self) -> HashSet<String> {
        let mut ids = HashSet::new();
        for (_, char) in &self.inputs {
            let Ok(clients) = char.SubscribedClients() else { continue };
            for i in 0..clients.Size().unwrap_or(0) {
                if let Ok(id) =
                    clients.GetAt(i).and_then(|c| c.Session()).and_then(|s| s.DeviceId()).and_then(|d| d.Id())
                {
                    ids.insert(id.to_string());
                }
            }
        }
        ids
    }

    fn subscriber(&self, report_id: u8, device_id: &str) -> Option<GattSubscribedClient> {
        let (_, char) = self.inputs.iter().find(|(id, _)| *id == report_id)?;
        let clients = char.SubscribedClients().ok()?;
        (0..clients.Size().ok()?)
            .filter_map(|i| clients.GetAt(i).ok())
            .find(|c| c.Session().and_then(|s| s.DeviceId()).and_then(|d| d.Id()).is_ok_and(|id| id == device_id))
    }

    /// Notify one host and report whether Windows delivered the update.
    fn notify(&self, report: &Report, client: &GattSubscribedClient) -> Result<bool> {
        let Some((_, char)) = self.inputs.iter().find(|(id, _)| *id == report.id()) else { return Ok(false) };
        let data = &report.as_bytes()[1..];
        self.values.lock().unwrap().insert((REPORT, Some((report.id(), INPUT))), data.to_vec());
        let result = char.NotifyValueForSubscribedClientAsync(&buffer(data)?, client)?.join()?;
        Ok(result.Status()? == GattCommunicationStatus::Success)
    }

    /// Expose the keyboard type on each connection.
    fn set_keyboard_type(&self, keyboard_type: &str) {
        if let Some(layout) = hid::feature_report(hid::KEYBOARD_ID, keyboard_type) {
            self.values.lock().unwrap().insert((REPORT, Some((hid::KEYBOARD_ID, FEATURE))), layout[1..].to_vec());
        }
    }

    /// Start advertising when needed so the Mac can discover the laptop.
    ///
    /// Windows can interrupt advertising immediately after pairing and reject an immediate restart. Check state
    /// before retrying.
    fn advertise(&self) {
        let Ok(status) = self.provider.AdvertisementStatus() else { return };
        if status == AdStatus::Started || status == AdStatus::StartedWithoutAllAdvertisementData {
            return;
        }
        if status == AdStatus::Aborted
            && let Err(e) = self.provider.StopAdvertising()
        {
            log::debug!("failed to stop advertising: {}", text(&e));
        }
        let started = GattServiceProviderAdvertisingParameters::new().and_then(|params| {
            params.SetIsConnectable(true)?;
            params.SetIsDiscoverable(true)?;
            self.provider.StartAdvertisingWithParameters(&params)
        });
        if let Err(e) = started {
            log::debug!("failed to start advertising: {}", text(&e));
            return;
        }
        if status == AdStatus::Aborted {
            log::info!("resumed advertising after Windows interruption");
        }
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        if let Ok(status) = self.provider.AdvertisementStatus()
            && (status == AdStatus::Started || status == AdStatus::StartedWithoutAllAdvertisementData)
        {
            let _ = self.provider.StopAdvertising();
        }
    }
}

/// Hold the deferral until the read request has a response.
fn serve_read(args: &GattReadRequestedEventArgs, key: Key, values: Values, may_read: MayRead) -> Result<()> {
    let deferral = args.GetDeferral()?;
    let device = args.Session().and_then(|s| s.DeviceId()).and_then(|d| d.Id()).map(|id| id.to_string());
    let answered = args.GetRequestAsync().and_then(|op| {
        let deferral = deferral.clone();
        op.when(move |request| {
            let result = request.and_then(|request| {
                let device = device?;
                let mut value = values.lock().unwrap().get(&key).cloned().unwrap_or_default();
                let trusted = key.1.is_none_or(|(_, kind)| kind != INPUT) || may_read(&device);
                if !trusted {
                    value.fill(0); // Return a released keyboard to other devices.
                }
                let note = if trusted { "" } else { " — returned empty value" };
                log::info!("{} reads {}{note}", address(&device), report_name(key));
                request.RespondWithValue(&buffer(&value)?)
            });
            if let Err(e) = result {
                log::warn!("GATT response to Mac: {}", text(&e));
            }
            let _ = deferral.Complete();
        })
    });
    if answered.is_err() {
        deferral.Complete()?;
    }
    answered
}

/// Serve writes with the same deferral lifetime as reads.
fn serve_write(args: &GattWriteRequestedEventArgs, key: Key, values: Values) -> Result<()> {
    let deferral = args.GetDeferral()?;
    let device = args.Session().and_then(|s| s.DeviceId()).and_then(|d| d.Id()).map(|id| id.to_string());
    let answered = args.GetRequestAsync().and_then(|op| {
        let deferral = deferral.clone();
        op.when(move |request| {
            let result = request.and_then(|request| {
                let value = bytes(&request.Value()?)?;
                let hex: String = value.iter().map(|b| format!("{b:02x}")).collect();
                log::info!("{} writes {}: {hex}", address(&device.unwrap_or_default()), report_name(key));
                if key.1.is_none_or(|(_, kind)| kind != FEATURE) {
                    values.lock().unwrap().insert(key, value); // Physical layout is fixed.
                }
                if request.Option()? == GattWriteOption::WriteWithResponse {
                    request.Respond()?;
                }
                Ok(())
            });
            if let Err(e) = result {
                log::warn!("GATT response to Mac: {}", text(&e));
            }
            let _ = deferral.Complete();
        })
    });
    if answered.is_err() {
        deferral.Complete()?;
    }
    answered
}

// Viewer and BLE link coordination

/// Wake a waiter after a subscription change, pairing request or shutdown.
#[derive(Default)]
struct Signal {
    set: Mutex<bool>,
    cv: Condvar,
}

impl Signal {
    fn raise(&self) {
        *self.set.lock().unwrap() = true;
        self.cv.notify_all();
    }

    /// Wait with an optional timeout and consume the signal.
    fn wait(&self, timeout: Option<Duration>) {
        let set = self.set.lock().unwrap();
        let mut set = match timeout {
            Some(t) => self.cv.wait_timeout_while(set, t, |s| !*s).unwrap().0,
            None => self.cv.wait_while(set, |s| !*s).unwrap(),
        };
        *set = false;
    }
}

type OnPaired = Box<dyn Fn(&str, &str) + Send + Sync>;

struct Inner {
    status: Status,
    /// Require a live connection and an input subscription.
    connected: AtomicBool,
    /// Windows ID of the paired Mac.
    host: Mutex<Option<String>>,
    keyboard_type: Mutex<&'static str>,
    /// Pending request to pair again.
    repair: AtomicBool,
    /// After the first request, advertise even before a host is known.
    asked: AtomicBool,
    /// On shutdown, suppress further retries.
    closing: AtomicBool,
    changed: Signal,
    pending: Mutex<Vec<Report>>,
    ready: Condvar,
    /// The current service has finished. Drain the report queue before exiting.
    finished: AtomicBool,
    service: Mutex<Option<Arc<Service>>>,
    /// Successful and failed deliveries since the last summary.
    sent: AtomicU32,
    lost: AtomicU32,
    on_paired: Option<OnPaired>,
}

impl Inner {
    fn host(&self) -> Option<String> {
        self.host.lock().unwrap().clone()
    }

    /// Wait for a change or timeout and report whether shutdown was requested.
    fn wait(&self, timeout: Option<Duration>) -> bool {
        if !self.closing.load(Ordering::Acquire) {
            self.changed.wait(timeout);
        }
        self.closing.load(Ordering::Acquire)
    }

    /// Wait the full interval unless shutting down.
    fn sleep(&self, time: Duration) -> bool {
        let until = Instant::now() + time;
        while !self.closing.load(Ordering::Acquire) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(50));
        }
        self.closing.load(Ordering::Acquire)
    }
}

/// Windows BLE link to the Mac.
pub struct BleLink {
    inner: Arc<Inner>,
    thread: Option<JoinHandle<()>>,
}

impl BleLink {
    /// Use the saved BLE host and invoke the pairing callback after a new bond.
    pub fn start(host: Option<String>, keyboard_type: &'static str, on_paired: Option<OnPaired>) -> BleLink {
        let inner = Arc::new(Inner {
            status: Status::default(),
            connected: AtomicBool::new(false),
            host: Mutex::new(host),
            keyboard_type: Mutex::new(keyboard_type),
            repair: AtomicBool::new(false),
            asked: AtomicBool::new(false),
            closing: AtomicBool::new(false),
            changed: Signal::default(),
            pending: Mutex::new(Vec::new()),
            ready: Condvar::new(),
            finished: AtomicBool::new(false),
            service: Mutex::new(None),
            sent: AtomicU32::new(0),
            lost: AtomicU32::new(0),
            on_paired,
        });
        let i = inner.clone();
        let thread = std::thread::Builder::new().name("ble".into()).spawn(move || run(&i)).ok();
        BleLink { inner, thread }
    }
}

impl Link for BleLink {
    fn state(&self) -> LinkState {
        self.inner.status.get()
    }

    fn name(&self) -> Option<String> {
        self.inner.status.name()
    }

    fn connected(&self) -> bool {
        self.inner.connected.load(Ordering::Acquire)
    }

    fn paired(&self) -> bool {
        self.inner.host().is_some()
    }

    fn send(&self, report: Report) {
        if self.connected() {
            self.inner.pending.lock().unwrap().push(report);
            self.inner.ready.notify_all();
        }
    }

    /// The Mac initiates BLE connections.
    fn wake(&self) {}

    /// Run radio activation off the UI thread and expose pending and failure states.
    fn power_on(&self) {
        let inner = self.inner.clone();
        if !inner.status.is_off() || inner.status.powering.swap(true, Ordering::AcqRel) {
            return;
        }
        inner.status.denied.store(false, Ordering::Release);
        let started = std::thread::Builder::new().name("bt-power".into()).spawn(move || {
            let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
            match power_on() {
                Ok(()) => log::info!("Bluetooth enabled from the app"),
                Err(Radio::Switch) => log::info!("Bluetooth disabled by hardware switch"),
                Err(_) => inner.status.denied.store(true, Ordering::Release),
            }
            inner.status.powering.store(false, Ordering::Release);
            inner.changed.raise(); // Recheck the adapter immediately.
            if com {
                unsafe { CoUninitialize() };
            }
        });
        if let Err(e) = started {
            log::warn!("cannot enable Bluetooth: {e}");
            self.inner.status.powering.store(false, Ordering::Release);
        }
    }

    fn set_keyboard_type(&self, keyboard_type: &'static str) {
        *self.inner.keyboard_type.lock().unwrap() = keyboard_type;
        if let Some(service) = self.inner.service.lock().unwrap().as_ref() {
            service.set_keyboard_type(keyboard_type);
        }
    }

    fn can_repair(&self) -> bool {
        true
    }

    /// Forget the existing Mac and wait for a new pairing.
    fn repair(&self) {
        self.inner.repair.store(true, Ordering::Release);
        self.inner.asked.store(true, Ordering::Release);
        self.inner.changed.raise();
    }

    fn repairing(&self) -> bool {
        let i = &self.inner;
        i.asked.load(Ordering::Acquire) && (i.repair.load(Ordering::Acquire) || i.host().is_none())
    }

    /// Drain pending reports, including key releases, before shutdown.
    fn stop(&mut self) {
        self.inner.closing.store(true, Ordering::Release);
        self.inner.changed.raise();
        self.inner.ready.notify_all();
        let deadline = Instant::now() + Duration::from_secs(3);
        if let Some(t) = self.thread.take() {
            while !t.is_finished() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(20));
            }
            if t.is_finished() {
                let _ = t.join();
            }
        }
    }
}

/// Retry Windows Bluetooth failures without restarting the viewer.
fn run(inner: &Arc<Inner>) {
    let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
    {
        // Drop Bluetooth objects before uninitializing COM.
        let mut watch = Watch::default();
        loop {
            match serve(inner, &mut watch) {
                Ok(()) if inner.closing.load(Ordering::Acquire) => break,
                // Wait for the radio and republish the service.
                Ok(()) => {}
                Err(e) => {
                    log::error!("Bluetooth: {}", text(&e));
                    inner.status.set(LinkState::Error(text(&e)));
                }
            }
            inner.connected.store(false, Ordering::Release);
            if inner.sleep(RESTART_DELAY) {
                break;
            }
        }
    }
    if com {
        unsafe { CoUninitialize() };
    }
}

/// Serve HID until the window closes.
fn serve(inner: &Arc<Inner>, watch: &mut Watch) -> Result<()> {
    while inner.host().is_none() && !inner.asked.load(Ordering::Acquire) {
        // Wait for a pairing request when no Mac has been configured.
        inner.status.set(LinkState::NotPaired);
        if inner.wait(None) {
            return Ok(());
        }
    }
    while let Some(problem) = adapter_problem()? {
        match problem {
            LinkState::BluetoothOff(radio) => inner.status.set_off(Some(radio)),
            problem => {
                inner.status.set_off(None);
                inner.status.set(problem);
            }
        }
        if inner.wait(Some(Duration::from_secs(2))) {
            return Ok(());
        }
    }
    inner.status.set_off(None);
    inner.status.set(LinkState::Connecting);
    log::info!("paired Mac: {}", inner.host().unwrap_or_else(|| "None".into()));
    let devices = DeviceLog::start()?;
    let weak: Weak<Inner> = Arc::downgrade(inner);
    let may_read: MayRead = Arc::new(move |id: &str| weak.upgrade().is_some_and(|i| i.host().as_deref() == Some(id)));
    let weak = Arc::downgrade(inner);
    let on_change = Arc::new(move || {
        if let Some(i) = weak.upgrade() {
            i.changed.raise();
        }
    });
    let keyboard_type = *inner.keyboard_type.lock().unwrap();
    let service = Arc::new(Service::publish(keyboard_type, may_read, on_change)?);
    *inner.service.lock().unwrap() = Some(service.clone());
    inner.finished.store(false, Ordering::Release);
    let result = std::thread::scope(|scope| {
        let pump = std::thread::Builder::new().name("ble-pump".into()).spawn_scoped(scope, || pump(inner, &service));
        let result = watch.run(inner, &service, &devices);
        {
            let _pending = inner.pending.lock().unwrap();
            inner.finished.store(true, Ordering::Release);
        }
        inner.ready.notify_all();
        if let Ok(pump) = pump {
            let _ = pump.join();
        }
        result
    });
    inner.service.lock().unwrap().take();
    result
}

/// Send reports in order and coalesce obsolete pointer motion.
fn pump(inner: &Inner, service: &Service) {
    loop {
        let mut batch = {
            let mut pending = inner.pending.lock().unwrap();
            // The lock protects finished. A timeout also catches changes to closing.
            while pending.is_empty()
                && !inner.finished.load(Ordering::Acquire)
                && !inner.closing.load(Ordering::Acquire)
            {
                pending = inner.ready.wait_timeout(pending, Duration::from_millis(200)).unwrap().0;
            }
            std::mem::take(&mut *pending)
        };
        if batch.is_empty() {
            return; // The producer stopped and no reports remain.
        }
        hid::drop_stale_motion(&mut batch);
        for report in &batch {
            notify(inner, service, report);
        }
    }
}

fn notify(inner: &Inner, service: &Service, report: &Report) {
    for attempt in 0..NOTIFY_ATTEMPTS {
        let Some(host) = inner.host() else { return };
        let Some(client) = service.subscriber(report.id(), &host) else { return };
        match service.notify(report, &client) {
            Ok(true) => {
                inner.sent.fetch_add(1, Ordering::Relaxed);
                return;
            }
            Ok(false) => {}
            Err(e) => log::debug!("notification failed: {}", text(&e)),
        }
        std::thread::sleep(Duration::from_millis(20 * (attempt as u64 + 1)));
    }
    inner.lost.fetch_add(1, Ordering::Relaxed);
    // Never log report payloads because they can contain keystrokes.
    log::warn!(
        "failed to deliver {} to Mac",
        if report.id() == hid::MOUSE_ID { "mouse report" } else { "keyboard report" }
    );
}

/// Connection monitoring state between polls.
#[derive(Default)]
struct Watch {
    /// The paired Mac once Windows resolves it.
    found: Option<Host>,
    ever_connected: bool,
    /// Short link count at the last successful connection.
    short_seen: u32,
    /// Existing Classic bonds before waiting for the Mac.
    computers: HashSet<String>,
    /// New Classic bonds discovered during pairing.
    caught: HashMap<String, BluetoothDevice>,
    /// Name of a Mac that chose Classic pairing.
    classic: Option<String>,
    /// Monitor the local Bluetooth radio.
    radio: Option<radios::Radio>,
    /// Unpaired subscribers already reported.
    strangers: HashSet<String>,
    stats_at: Option<Instant>,
}

impl Watch {
    /// Check subscribers and advertising on subscription changes and at regular intervals.
    fn run(&mut self, inner: &Inner, service: &Service, devices: &DeviceLog) -> Result<()> {
        (self.found, self.ever_connected, self.short_seen, self.radio) = (None, false, 0, None);
        loop {
            if let Some(off) = self.radio_off() {
                inner.connected.store(false, Ordering::Release);
                inner.pending.lock().unwrap().clear();
                inner.status.set_off(Some(off));
                return Ok(());
            }
            if let Err(e) = self.check(inner, service, devices) {
                // Retry canceled Windows queries without treating them as a disconnect.
                log::warn!("Mac connection check failed: {}", text(&e));
            }
            self.log_stats(inner);
            if inner.wait(Some(WATCH_INTERVAL)) {
                return Ok(());
            }
        }
    }

    /// Return a known radio-off reason, if any.
    fn radio_off(&mut self) -> Option<Radio> {
        if self.radio.is_none() {
            let adapter = BluetoothAdapter::GetDefaultAsync().and_then(|op| op.join());
            self.radio = adapter.and_then(|a| a.GetRadioAsync()).and_then(|op| op.join()).ok();
        }
        radio_off(self.radio.as_ref()?).ok().flatten()
    }

    fn check(&mut self, inner: &Inner, service: &Service, devices: &DeviceLog) -> Result<()> {
        if inner.repair.swap(false, Ordering::AcqRel) {
            (self.found, self.ever_connected) = (None, false);
            self.forget(inner)?;
        }
        service.advertise(); // Windows can stop advertising when the radio turns off.
        let set = |state| {
            inner.connected.store(false, Ordering::Release);
            inner.status.set(state);
        };
        let host = match inner.host() {
            Some(host) => host,
            None => {
                self.found = self.trust_first(inner, service);
                match inner.host() {
                    Some(host) => host,
                    None => return self.wait_for_mac(inner, set),
                }
            }
        };
        if self.found.is_none() {
            let Some(found) = Host::find(&host) else {
                set(LinkState::Unpaired(Unpaired::ByLaptop));
                return Ok(());
            };
            log::info!("Mac on Windows: {}", found.describe_bond());
            self.found = Some(found);
        }
        let Some(found) = self.found.as_mut() else { return Ok(()) };
        inner.status.set_name(Some(&found.name));
        let subscribed = service.inputs.iter().any(|(id, _)| service.subscriber(*id, &host).is_some());
        let short = devices.short_links(&host);
        let connected = inner.connected.load(Ordering::Acquire);
        if subscribed && found.link_up() {
            self.short_seen = short;
            if !connected {
                log::info!("{} connected: {}", found.name, describe_link(&found.device));
                found.speed_up();
                self.ever_connected = true;
                inner.status.set(LinkState::Connected { since: Instant::now() });
                inner.connected.store(true, Ordering::Release);
            }
        } else if found.paired && short.saturating_sub(self.short_seen) >= SHORT_LINKS {
            // Repeated immediate disconnects suggest the Mac no longer recognizes the HID service.
            inner.pending.lock().unwrap().clear();
            set(LinkState::Unpaired(Unpaired::Unrecognized));
        } else if connected || self.ever_connected {
            inner.pending.lock().unwrap().clear();
            set(LinkState::Lost(Why::Dropped));
        } else if !found.paired {
            // The Windows bond was removed or lacks BLE support.
            let why = if found.classic().is_some() { Unpaired::AsComputer } else { Unpaired::ByLaptop };
            set(LinkState::Unpaired(why));
        } else {
            // Wait for the awake Mac to initiate its first connection.
            set(LinkState::Lost(Why::NoAnswer));
        }
        Ok(())
    }

    /// Show pairing instructions until a Mac is known.
    fn wait_for_mac(&mut self, inner: &Inner, set: impl Fn(LinkState)) -> Result<()> {
        if inner.connected.load(Ordering::Acquire) || self.ever_connected {
            inner.pending.lock().unwrap().clear();
            set(LinkState::Lost(Why::Dropped));
            return Ok(());
        }
        self.catch_classic()?;
        set(LinkState::Pairing(match &self.classic {
            Some(name) => Pairing::AsComputer(name.clone()),
            None => Pairing::Waiting,
        }));
        Ok(())
    }

    /// Count delivered reports to diagnose missing input.
    fn log_stats(&mut self, inner: &Inner) {
        let at = *self.stats_at.get_or_insert_with(Instant::now);
        if at.elapsed() < STATS_INTERVAL {
            return;
        }
        let (sent, lost) = (inner.sent.swap(0, Ordering::Relaxed), inner.lost.swap(0, Ordering::Relaxed));
        if sent > 0 || lost > 0 {
            log::info!("Mac reports in {:.0} s: {sent} delivered, {lost} lost", at.elapsed().as_secs_f64());
        }
        self.stats_at = Some(Instant::now());
    }

    /// Remove the old bond before starting a fresh Windows pairing.
    fn forget(&mut self, inner: &Inner) -> Result<()> {
        let old = inner.host.lock().unwrap().take();
        inner.pending.lock().unwrap().clear();
        inner.connected.store(false, Ordering::Release);
        inner.status.set_name(None);
        self.classic = None;
        self.strangers.clear();
        // Handle a previous attempt that paired as a computer.
        let mut devices: Vec<(String, &str, DeviceInformation)> = std::mem::take(&mut self.caught)
            .into_values()
            .filter_map(|d| Some((d.Name().ok()?.to_string(), "BluetoothDevice", d.DeviceInformation().ok()?)))
            .collect();
        if let Some(host) = old.as_deref().and_then(Host::find) {
            inner.status.set(LinkState::Pairing(Pairing::Forgetting));
            if let Ok(info) = host.device.DeviceInformation() {
                devices.push((host.name.clone(), "BluetoothLEDevice", info));
            }
            if let Some(classic) = host.classic()
                && let Ok(info) = classic.DeviceInformation()
            {
                let name = classic.Name().map(|n| n.to_string()).unwrap_or_default();
                devices.push((name, "BluetoothDevice", info));
            }
        }
        for (name, kind, info) in devices {
            let result = unpair(&info);
            log::info!(
                "removed {} from paired devices ({kind}): {result}",
                if name.is_empty() { "Mac" } else { &name }
            );
            if !unpaired(&result) {
                inner.status.set(LinkState::Pairing(Pairing::NotForgotten(result)));
                inner.wait(Some(Duration::from_secs(5))); // Keep the message visible long enough to read.
            }
        }
        // Record existing Classic bonds so the next check identifies new ones.
        self.computers = paired_computers()?.into_keys().collect();
        Ok(())
    }

    /// Detect a Classic-only pairing while waiting for a BLE bond.
    ///
    /// A computer pairing alone does not expose the HID service. Check both transports before warning.
    fn catch_classic(&mut self) -> Result<()> {
        for (id, device) in paired_computers()? {
            if !self.computers.contains(&id) && !self.caught.contains_key(&id) {
                let name = device.Name().map(|n| n.to_string()).unwrap_or_default();
                log::info!("{name} ({}) paired over Classic Bluetooth", address(&id));
                self.caught.insert(id, device);
            }
        }
        // The LE bond can appear just after the Classic one. Recheck each time.
        let alone: Vec<String> = self
            .caught
            .values()
            .filter(|d| !d.BluetoothAddress().is_ok_and(le_paired))
            .map(|d| d.Name().map(|n| n.to_string()).unwrap_or_default())
            .collect();
        if let Some(name) = alone.first() {
            if self.classic.is_none() {
                log::warn!("{name} paired only as a computer over Classic Bluetooth");
            }
            self.classic = Some(name.clone());
        } else {
            self.classic = None;
        }
        Ok(())
    }

    /// Save the first paired report subscriber as the new Mac.
    fn trust_first(&mut self, inner: &Inner, service: &Service) -> Option<Host> {
        for id in service.subscribers() {
            match Host::find(&id) {
                Some(host) if host.paired => {
                    *inner.host.lock().unwrap() = Some(id.clone());
                    match crate::config::set("ble_host", serde_json::json!(id)) {
                        Ok(()) => log::info!(
                            "paired with {} ({id}), saved to {}",
                            host.name,
                            crate::config::config_path().display()
                        ),
                        Err(e) => log::warn!("paired with {} ({id}), could not save to config.json: {e}", host.name),
                    }
                    log::info!("Mac on Windows: {}", host.describe_bond());
                    if let Some(on_paired) = &inner.on_paired {
                        on_paired(&id, &host.name);
                    }
                    return Some(host);
                }
                _ => {
                    if self.strangers.insert(id.clone()) {
                        log::info!("unpaired device {id} subscribed to reports. Waiting for pairing.");
                    }
                }
            }
        }
        None
    }
}

/// The Windows pairing command forgets the old host and waits for a paired HID subscriber.
pub fn pair(timeout: Duration, keyboard_type: &'static str) -> i32 {
    let (paired, done) = std::sync::mpsc::channel();
    let on_paired: OnPaired = Box::new(move |_, _| {
        log::info!("Now launch bluekvm");
        let _ = paired.send(());
    });
    let host = crate::config::load().get("ble_host").and_then(|v| v.as_str()).map(str::to_owned);
    let mut link = BleLink::start(host, keyboard_type, Some(on_paired));
    link.repair();
    let code = match done.recv_timeout(timeout) {
        Ok(()) => 0,
        Err(_) => {
            log::error!("Mac did not connect");
            1
        }
    };
    link.stop();
    code
}
