//! A stateful in-memory device with the design's sample data, for `--mock` and for tests.
//!
//! By default it can do what `HelperBackend` can and no more, so a test cannot pass on behaviour
//! the device does not have. What tests need beyond that, such as failures, slowness or stepped
//! installs, is switched on through [`TestKnobs`], so each test that uses it says so.

use std::collections::{BTreeMap, HashMap};

use nodo_api::{
    ApiError, Backend, Exposure, Origin, PublicAlias, Request, Response, Rollback, RollbackStage, ServiceState, ServiceStatus,
    SettingInput, SettingLiteral,
};

use crate::model::*;
use crate::secret::Secret;

/// The passphrase the mock device accepts. It is sample data and protects nothing.
pub const MOCK_PASSPHRASE: &str = "monokulo";

/// A port the mock's monero-daemon occupies, used to demonstrate a settings rollback.
const CLASHING_PORT: &str = "18081";

/// One install step every this many polls, slow enough to watch at the runtime's tick rate.
const POLLS_PER_STEP: u32 = 4;

fn s(text: &str) -> String {
    text.to_owned()
}

fn service(id: &str, state: ServiceState, detail: &str) -> ServiceStatus {
    let origin = if id == "cuprated" { Origin::System } else { Origin::Feed(Some(s("community"))) };
    ServiceStatus { id: s(id), state, detail: s(detail), roles: Vec::new(), origin, uptime_secs: None, data_drive: false }
}

/// A running service that has been up for `secs`.
fn running(id: &str, secs: u64) -> ServiceStatus {
    ServiceStatus { uptime_secs: Some(secs), ..service(id, ServiceState::Running, "") }
}

fn need(name: &str, source: Option<&str>) -> Need {
    Need { name: s(name), met: true, source: source.map(s) }
}

pub fn sample_address() -> String {
    let mut address = s("48edfHu7V9Z84Y");
    address.extend(std::iter::repeat_n('x', 95 - address.len()));
    address
}

struct InstallJob {
    snapshot: InstallSnapshot,
    current: usize,
    polls: u32,
    fails_at_end: bool,
}

/// How many steps an install shows, from `install_snapshot`.
const INSTALL_STEPS: usize = 8;

/// Behaviour the real device does not have by default, for tests that need it. All of it starts
/// off, matching `HelperBackend`; a test switches on only what it exercises.
#[derive(Debug, Clone)]
pub struct TestKnobs {
    /// What the mock says it can do, and does. Starts as `HelperBackend::CAPABILITIES`; a test
    /// may raise it to drive the screens for a backend that can do more, such as stepped installs.
    pub capabilities: Capabilities,
    /// Makes every helper call this slow, to show the screen stays responsive meanwhile.
    pub delay: Option<std::time::Duration>,
    /// Makes applying a site's protections fail, to exercise that failure path.
    pub fail_public_access: bool,
    /// Makes a USB restore fail with this reason, as a pulled drive would.
    pub restore_failure: Option<String>,
    /// Makes reading the provider catalog fail with this reason.
    pub providers_failure: Option<String>,
    /// Makes checking for updates and refreshing, switching or removing a source fail with this.
    pub feeds_failure: Option<String>,
    /// Sources that cannot be read, by name, with the helper's problem. A check or refresh still
    /// succeeds, as the helper's does, and marks each of them unreachable with its problem.
    pub unreadable_feeds: Vec<(String, String)>,
    /// Makes the system snapshot check fail with this, as it does on a device that cannot reach
    /// the snapshot server. The apps are checked all the same.
    pub system_check_failure: Option<String>,
    /// Makes reading the Wi-Fi and Bluetooth state fail with this reason.
    pub radios_failure: Option<String>,
    /// Updates the helper refuses before changing anything, by name, with its reason, as it
    /// refuses one whose data drive has no room for a copy.
    pub update_refusals: Vec<(String, String)>,
    /// Plays the touchscreen's socket, with this as the screen PIN: the screen requests are
    /// answered, and every change is refused with `ApiError::Locked` until the PIN unlocked it.
    pub screen_pin: Option<String>,
    /// Plays the web GUI's own socket: until `WebGuiLogin` gave the device passphrase, every
    /// request but that one and `WebGuiStatus` is refused with `ApiError::web_login_required`,
    /// and the web GUI's switch is never taken. Off, the mock is the main socket: it takes the
    /// switch and refuses the login.
    pub web_socket: bool,
    /// A login over the web GUI's socket leaves the device locked, as when its storage could
    /// not be opened.
    pub web_login_keeps_locked: bool,
    /// The device has no address on the home network yet, so a web GUI that is on only waits.
    pub web_gui_waiting: bool,
}

/// The web GUI as the helper keeps it. There is one for the device, so every `MockBackend` made
/// for the same device shares it (`mock.web_gui = other.web_gui.clone()`), as every connection
/// shares the helper's.
#[derive(Debug, Default)]
pub struct MockWebGui {
    /// The owner turned it on.
    pub enabled: std::sync::atomic::AtomicBool,
    /// Somebody is logged in on its socket.
    pub open: std::sync::atomic::AtomicBool,
    /// The logins and logouts its socket took, in order.
    pub log: std::sync::Mutex<Vec<&'static str>>,
}

impl Default for TestKnobs {
    fn default() -> Self {
        Self {
            capabilities: crate::helper_backend::HelperBackend::CAPABILITIES,
            delay: None,
            fail_public_access: false,
            restore_failure: None,
            providers_failure: None,
            feeds_failure: None,
            unreadable_feeds: Vec::new(),
            system_check_failure: None,
            radios_failure: None,
            screen_pin: None,
            web_socket: false,
            web_login_keeps_locked: false,
            web_gui_waiting: false,
            update_refusals: Vec::new(),
        }
    }
}

pub struct MockBackend {
    /// Every `Backend` request received, so tests can assert what would reach the helper.
    pub calls: Vec<Request>,
    pub services: Vec<ServiceStatus>,
    pub catalog: Vec<PackageSummary>,
    pub feeds: Vec<Feed>,
    pub updates: Vec<UpdateItem>,
    pub web: WebOverview,
    pub drive: Option<DriveFailure>,
    pub forms: HashMap<String, SettingsForm>,
    /// What other apps offer to reference, as the helper lists it, with grants the user gave.
    pub references: Vec<nodo_api::ReferenceOption>,
    pub public_access: BTreeMap<String, PublicAccess>,
    /// The connected provider accounts, as the helper would report them.
    pub connected: Vec<ConnectedProvider>,
    pub auto_update: AutoUpdatePrefs,
    /// Test-only behaviour, all off by default. See [`TestKnobs`].
    pub knobs: TestKnobs,
    /// First boot: no device passphrase yet.
    pub setup_needed: bool,
    /// The helper lost the device key, as after a restart, with no app waiting for it.
    pub key_locked: bool,
    pub ssh_keys: Vec<nodo_api::SshKey>,
    /// The node's onion service.
    pub node_onion: nodo_api::NodeOnion,
    pub rollbacks: Vec<nodo_api::RollbackOption>,
    /// Update events, including failed updates that were rolled back.
    pub update_history: Vec<nodo_api::UpdateEvent>,
    /// Updates the next check finds, as a feed publishing new versions would.
    pub published: Vec<UpdateItem>,
    pub wifi: nodo_api::WifiStatus,
    /// Networks in range, with the passphrase each accepts.
    pub access_points: Vec<(nodo_api::WifiNetwork, String)>,
    pub bluetooth: nodo_api::BluetoothStatus,
    /// Devices a Bluetooth scan finds.
    pub nearby: Vec<nodo_api::BluetoothDevice>,
    /// Bundle heads by name, with what their review shows. None by default.
    pub bundles: HashMap<String, nodo_api::BundleReview>,
    /// Installed apps with a setup page, and the page each shows.
    pub owner_views: BTreeMap<String, (String, nodo_api::OwnerPageView)>,
    /// Every bundle install asked for: the answers and data drive choices it carried.
    pub bundle_installs: Vec<(Vec<nodo_api::BundleAnswer>, Vec<String>)>,
    /// The web GUI's switch and login gate. Off on a new device. See [`MockWebGui`].
    pub web_gui: std::sync::Arc<MockWebGui>,
    reach_attempts: HashMap<String, u32>,
    job: Option<InstallJob>,
    /// The screen PIN was given, while `knobs.screen_pin` plays the touchscreen's socket.
    screen_unlocked: bool,
    /// The refusals for want of an unlock, each once, as `HelperBackend` notes them.
    refused: Vec<ApiError>,
}

impl Default for MockBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl MockBackend {
    /// Reads every switched-on source again, as the helper's refresh does: those the knobs make
    /// unreadable are marked with their problem, and the rest answer, or keep the problem they had.
    fn read_feeds(&mut self) {
        for feed in &mut self.feeds {
            if matches!(feed.status, FeedStatus::Disabled | FeedStatus::Blocked) {
                continue;
            }
            if let Some((_, problem)) = self.knobs.unreadable_feeds.iter().find(|(name, _)| *name == feed.name) {
                feed.status = FeedStatus::Unreachable(problem.clone());
            }
            if feed.status == FeedStatus::Healthy {
                feed.checked = s("just now");
            }
        }
    }

    /// The first connected domain is what the older single-provider fields show.
    fn sync_web_domain(&mut self) {
        let first = self.connected.iter().find_map(|p| p.domains.first().map(|d| (p.name.clone(), d.name.clone())));
        let (provider, domain) = first.unwrap_or_default();
        self.web.provider = provider;
        self.web.domain = domain;
    }

    /// The domains sites can use: each connected one, held by the provider connected first.
    fn owned_domains(&self) -> Vec<String> {
        self.connected.iter().flat_map(|p| p.domains.iter()).filter(|d| d.held_by.is_none()).map(|d| d.name.clone()).collect()
    }

    fn under_a_domain(&self, host: &str) -> bool {
        self.connected
            .iter()
            .flat_map(|p| p.domains.iter())
            .any(|d| d.held_by.is_none() && (host == d.name || host.ends_with(&format!(".{}", d.name))))
    }

    pub fn new() -> Self {
        Self {
            calls: Vec::new(),
            services: sample_services(),
            catalog: sample_catalog(),
            feeds: sample_feeds(),
            updates: sample_updates(),
            web: sample_web(),
            drive: None,
            forms: sample_forms(),
            references: sample_reference_options(),
            public_access: BTreeMap::new(),
            connected: vec![ConnectedProvider {
                id: s("porkbun"),
                name: s("Porkbun"),
                domains: vec![ConnectedDomain { name: s("example.com"), used_by: Vec::new(), held_by: None }],
                lists_domains: true,
                problem: None,
                key: Some((s("api_key"), s("pk1_3f9a…c2d1"))),
                checked: Some(s("Just now")),
                blocked: Vec::new(),
            }],
            auto_update: sample_auto_update(),
            knobs: TestKnobs::default(),
            setup_needed: false,
            key_locked: false,
            ssh_keys: vec![nodo_api::SshKey {
                algorithm: s("ssh-ed25519"),
                fingerprint: s("SHA256:mockmockmockmockmockmockmockmockmockmockmo"),
                comment: s("laptop"),
            }],
            node_onion: nodo_api::NodeOnion {
                provider: s("cuprated"),
                enabled: true,
                restricted_rpc: true,
                port: 18081,
                address: Some(s("nod…xyz.onion:18081")),
            },
            rollbacks: vec![
                nodo_api::RollbackOption {
                    package: s("moneropay"),
                    current: s("2.7.0_1"),
                    previous: s("2.6.1_1"),
                    blocked: None,
                },
                nodo_api::RollbackOption {
                    package: s("wallet-relay"),
                    current: s("0.4.0_1"),
                    previous: s("0.3.2_1"),
                    blocked: Some(s("its data is in layout 2")),
                },
            ],
            update_history: vec![nodo_api::UpdateEvent {
                at: 1_794_009_600,
                package: s("bell"),
                from: s("1.2.0_1"),
                to: s("1.3.0_1"),
                kind: nodo_api::UpdateEventKind::RolledBack { reason: s("bell did not pass its health check") },
            }],
            published: Vec::new(),
            wifi: sample_wifi(),
            access_points: sample_access_points(),
            bluetooth: sample_bluetooth(),
            nearby: vec![bt_device("AA:BB:CC:00:00:03", "Kitchen Speaker", "audio-card", false, false, -71)],
            reach_attempts: HashMap::new(),
            bundles: HashMap::new(),
            owner_views: BTreeMap::new(),
            bundle_installs: Vec::new(),
            web_gui: std::sync::Arc::default(),
            job: None,
            screen_unlocked: false,
            refused: Vec::new(),
        }
    }

    /// Refuses for want of an unlock, and notes it for `take_refusals`.
    fn refuse(&mut self, reason: &str) -> ApiError {
        let refusal = ApiError::Locked(reason.to_owned());
        if !self.refused.contains(&refusal) {
            self.refused.push(refusal.clone());
        }
        refusal
    }

    /// What the touchscreen's socket does before any change: refuses it until the screen PIN was
    /// given. Nothing unless `knobs.screen_pin` is set.
    fn screen_gate(&mut self) -> Result<(), ApiError> {
        if self.knobs.screen_pin.is_some() && !self.screen_unlocked {
            return Err(self.refuse("enter the screen PIN to make changes"));
        }
        Ok(())
    }

    fn web_gui_status(&self) -> nodo_api::WebGuiStatus {
        use std::sync::atomic::Ordering::SeqCst;
        let enabled = self.web_gui.enabled.load(SeqCst);
        let open = self.knobs.web_socket && self.web_gui.open.load(SeqCst);
        if self.knobs.web_socket && !open {
            // Not logged in: on or off, and nothing about the device or its network.
            return nodo_api::WebGuiStatus { enabled, url: None, waiting: false, open: false };
        }
        let waiting = enabled && self.knobs.web_gui_waiting;
        nodo_api::WebGuiStatus { enabled, url: (enabled && !waiting).then(|| nodo_api::WEBGUI_URL.to_owned()), waiting, open }
    }

    /// The web GUI's own requests, as the socket the knobs choose answers them. `None` for a
    /// request that goes on to the rest of the mock.
    fn web_gui_request(&mut self, request: &Request) -> Option<Result<Response, ApiError>> {
        use std::sync::atomic::Ordering::SeqCst;
        let record = |gate: &MockWebGui, what: &'static str| gate.log.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).push(what);
        if !self.knobs.web_socket {
            // The main socket, or the touchscreen's when `screen_pin` is set.
            return match request {
                Request::WebGuiStatus => Some(Ok(Response::WebGui(self.web_gui_status()))),
                Request::WebGuiLogin { .. } | Request::WebGuiLogout => Some(Err(ApiError::Denied)),
                Request::SetWebGui(_) if self.knobs.screen_pin.is_some() => Some(Err(ApiError::Denied)),
                // Its login is the device passphrase, so there must be one.
                Request::SetWebGui(true) if self.setup_needed => Some(Err(ApiError::NotSetUp)),
                Request::SetWebGui(enabled) => {
                    self.web_gui.enabled.store(*enabled, SeqCst);
                    if !enabled {
                        self.web_gui.open.store(false, SeqCst);
                    }
                    Some(Ok(Response::WebGui(self.web_gui_status())))
                }
                _ => None,
            };
        }
        match request {
            Request::WebGuiStatus => Some(Ok(Response::WebGui(self.web_gui_status()))),
            Request::WebGuiLogin { passphrase } => Some(if self.setup_needed {
                Err(ApiError::NotSetUp)
            } else if !self.web_gui.enabled.load(SeqCst) {
                Err(ApiError::Failed(nodo_api::WEBGUI_TURNED_OFF.to_owned()))
            } else if passphrase.expose() != MOCK_PASSPHRASE {
                Err(ApiError::BadPassphrase)
            } else {
                // The same secret unlocks the device, so the owner is not asked for it twice.
                if !self.knobs.web_login_keeps_locked {
                    self.finish_unlock();
                }
                self.web_gui.open.store(true, SeqCst);
                record(&self.web_gui, "login");
                Ok(Response::WebGui(self.web_gui_status()))
            }),
            _ if !self.web_gui.open.load(SeqCst) => Some(Err(ApiError::web_login_required())),
            Request::WebGuiLogout => {
                self.web_gui.open.store(false, SeqCst);
                record(&self.web_gui, "logout");
                Some(Ok(Response::Ok))
            }
            Request::SetWebGui(_) | Request::ScreenUnlock { .. } | Request::ScreenLock => Some(Err(ApiError::Denied)),
            _ => None,
        }
    }

    fn screen_status(&self) -> nodo_api::ScreenStatus {
        nodo_api::ScreenStatus { pin_set: self.knobs.screen_pin.is_some(), unlocked: self.screen_unlocked }
    }

    /// Whether the touchscreen's socket would ask for the PIN before this request. Unlocking the
    /// device is let through, since the passphrase is the proof.
    fn changes(request: &Request) -> bool {
        matches!(
            request,
            Request::StartService { .. }
                | Request::RestartService { .. }
                | Request::StopService { .. }
                | Request::RemovePackage { .. }
                | Request::SetGrant { .. }
                | Request::ApplySettings { .. }
                | Request::SetExposure { .. }
                | Request::InitEncryption { .. }
                | Request::SetNodeOnion { .. }
                | Request::SetWifiEnabled { .. }
                | Request::JoinWifi(_)
                | Request::ForgetWifi { .. }
                | Request::SetBluetoothEnabled { .. }
                | Request::PairBluetooth { .. }
                | Request::ConnectBluetooth { .. }
                | Request::RemoveBluetooth { .. }
                | Request::RollbackPackage { .. }
        )
    }

    /// Onion exposure as the helper would report it, from the sites' saved exposure.
    pub fn onion_status(&self) -> nodo_api::OnionStatus {
        let sites = self
            .web
            .sites
            .iter()
            .map(|site| nodo_api::SiteOnion {
                id: nodo_api::SiteId { package: site.package.clone(), site: s("web") },
                exposure: site.exposure,
                // moneropay is tied to one base URL in the sample data.
                multi_address: site.package != "moneropay",
                locked: site.locked,
                url: site.exposure.onion.then(|| site.onion_url.clone()),
            })
            .collect();
        nodo_api::OnionStatus { tor_installed: true, tor_running: true, node: Some(self.node_onion.clone()), sites }
    }

    /// A mock whose installs report their steps as they go and can be cancelled, which the helper
    /// cannot do. For tests of those screens only.
    pub fn with_stepped_installs() -> Self {
        let mut mock = Self::new();
        mock.knobs.capabilities.install_progress = true;
        mock.knobs.capabilities.cancel_install = true;
        mock
    }

    /// The end of an install: every step done and the package installed, or the last step
    /// failed and what it added removed.
    fn finish_install(&mut self, id: &PackageId, version: &str, fails: bool) -> InstallSnapshot {
        if fails {
            let mut snapshot = install_snapshot(id, version, INSTALL_STEPS - 1);
            snapshot.steps[INSTALL_STEPS - 1].state = StepState::Failed;
            snapshot.outcome = InstallOutcome::Failed(s("Health check failed. What this install added has been removed."));
            return snapshot;
        }
        let mut snapshot = install_snapshot(id, version, INSTALL_STEPS);
        snapshot.outcome = InstallOutcome::Succeeded;
        if let Some(pkg) = self.catalog.iter_mut().find(|pkg| &pkg.id == id) {
            pkg.status = PackageStatus::Installed;
        }
        if !self.auto_update.packages.iter().any(|entry| entry.name == id.name) {
            let third_party = id.feed != "official" && id.feed != "monokulo";
            self.auto_update.packages.push(AutoUpdateEntry::new(&id.name, &id.feed, third_party, "Installed just now"));
        }
        snapshot
    }

    /// The data drive scenario: the node cannot start and everything else waits for it.
    pub fn with_missing_drive() -> Self {
        let mut mock = Self::new();
        mock.drive = Some(sample_drive_failure());
        for svc in &mut mock.services {
            svc.state = if svc.id == "cuprated" { ServiceState::Stopped } else { ServiceState::Waiting };
            svc.detail = s("waiting for the data drive");
            svc.uptime_secs = None;
        }
        mock
    }

    fn finish_unlock(&mut self) {
        self.key_locked = false;
        for svc in &mut self.services {
            if svc.state == ServiceState::Locked || svc.id == "bell" {
                svc.state = ServiceState::Running;
                svc.detail.clear();
                svc.uptime_secs = Some(0);
            }
        }
        for site in &mut self.web.sites {
            site.locked = false;
        }
    }

    fn is_locked(&self) -> bool {
        self.key_locked || self.services.iter().any(|svc| svc.state == ServiceState::Locked)
    }
}

impl MockBackend {
    /// Refuses a label another feed is already called by, in the helper's words.
    fn label_free(&self, name: Option<&str>, label: &str) -> Result<(), String> {
        let taken = self.feeds.iter().filter(|feed| Some(feed.name.as_str()) != name).any(|feed| {
            feed.name.eq_ignore_ascii_case(label) || feed.label.as_deref().is_some_and(|l| l.eq_ignore_ascii_case(label))
        });
        if taken {
            return Err(format!("another feed is already called {label}"));
        }
        Ok(())
    }

    /// The networks in range, marked as saved and joined as the helper marks them.
    pub fn wifi_networks(&self) -> Vec<nodo_api::WifiNetwork> {
        self.access_points
            .iter()
            .map(|(network, _)| {
                let mut network = network.clone();
                network.saved = self.wifi.saved.iter().any(|s| s.ssid == network.ssid);
                network.connected = self.wifi.link == nodo_api::WifiLink::Connected
                    && self.wifi.ssid.as_deref() == Some(network.ssid.as_str());
                network
            })
            .collect()
    }

    /// The helper's rules: a passphrase the network accepts, and an open network only when the
    /// owner accepted that its traffic is not encrypted.
    fn join_wifi(&mut self, join: nodo_api::WifiJoin) -> Result<Response, ApiError> {
        if !self.wifi.enabled {
            return Err(ApiError::Failed(s("Wi-Fi is off. Turn it on first.")));
        }
        let (network, accepts) = self
            .access_points
            .iter()
            .find(|(n, _)| n.ssid == join.ssid)
            .cloned()
            .ok_or_else(|| ApiError::Failed(format!("{} is not in range. Nothing was saved.", join.ssid)))?;
        if network.security == nodo_api::WifiSecurity::Open {
            if !join.accept_open {
                return Err(ApiError::NeedsConfirmation(format!("{} is an open network", join.ssid)));
            }
        } else if join.passphrase.as_ref().map(|p| p.expose()) != Some(accepts.as_str()) {
            return Err(ApiError::Failed(format!("{} refused the passphrase. Nothing was saved.", join.ssid)));
        }
        self.wifi.saved.retain(|n| n.ssid != join.ssid);
        self.wifi.saved.push(nodo_api::SavedWifi {
            ssid: join.ssid.clone(),
            security: network.security,
            added_at: 1_794_009_600,
        });
        self.wifi.link = nodo_api::WifiLink::Connected;
        self.wifi.ssid = Some(join.ssid);
        self.wifi.signal_dbm = Some(network.signal_dbm);
        self.wifi.frequency_mhz = Some(network.frequency_mhz);
        self.wifi.security = Some(network.security);
        self.wifi.address = Some(s("192.168.1.57"));
        Ok(Response::Wifi(self.wifi.clone()))
    }
}

fn wifi_network(ssid: &str, signal_dbm: i32, frequency_mhz: u32, security: nodo_api::WifiSecurity) -> nodo_api::WifiNetwork {
    nodo_api::WifiNetwork { ssid: s(ssid), signal_dbm, frequency_mhz, security, saved: false, connected: false }
}

/// The design's Wi-Fi: on, joined to the home network, with a travel hotspot saved.
pub fn sample_wifi() -> nodo_api::WifiStatus {
    use nodo_api::WifiSecurity::*;
    nodo_api::WifiStatus {
        unavailable: None,
        interface: Some(s("wlan0")),
        enabled: true,
        link: nodo_api::WifiLink::Connected,
        ssid: Some(s("home-5G")),
        signal_dbm: Some(-48),
        frequency_mhz: Some(5180),
        security: Some(Wpa2Wpa3Personal),
        address: Some(s("192.168.1.57")),
        wired_up: true,
        saved: vec![
            nodo_api::SavedWifi { ssid: s("home-5G"), security: Wpa2Wpa3Personal, added_at: 1_794_009_600 },
            nodo_api::SavedWifi { ssid: s("travel-hotspot"), security: Wpa2Personal, added_at: 1_794_009_700 },
        ],
    }
}

/// Networks in range, strongest first, with the passphrase each accepts.
pub fn sample_access_points() -> Vec<(nodo_api::WifiNetwork, String)> {
    use nodo_api::WifiSecurity::*;
    vec![
        (wifi_network("home-5G", -48, 5180, Wpa2Wpa3Personal), s("correct horse battery")),
        (wifi_network("Cafe Libre", -61, 2437, Open), String::new()),
        (wifi_network("neighbour", -70, 2412, Wpa3Personal), s("not ours at all")),
        (wifi_network("office-staff", -79, 5500, Enterprise), String::new()),
    ]
}

fn bt_device(address: &str, name: &str, icon: &str, paired: bool, connected: bool, rssi: i16) -> nodo_api::BluetoothDevice {
    nodo_api::BluetoothDevice {
        address: s(address),
        name: s(name),
        kind: Some(s(icon)),
        paired,
        trusted: paired,
        connected,
        rssi: Some(rssi),
    }
}

/// The design's Bluetooth: on, a keyboard paired and connected, headphones paired.
pub fn sample_bluetooth() -> nodo_api::BluetoothStatus {
    nodo_api::BluetoothStatus {
        unavailable: None,
        enabled: true,
        powered: true,
        controller: Some(s("D8:3A:DD:41:07:2C")),
        devices: vec![
            bt_device("AA:BB:CC:00:00:01", "K380 Keyboard", "input-keyboard", true, true, -52),
            bt_device("AA:BB:CC:00:00:02", "WH-1000XM4", "audio-headset", true, false, -66),
        ],
        pairing: None,
    }
}

impl Backend for MockBackend {
    fn call(&mut self, request: Request) -> Result<Response, ApiError> {
        if let Some(delay) = self.knobs.delay {
            std::thread::sleep(delay);
        }
        self.calls.push(request.clone());
        if let Some(answer) = self.web_gui_request(&request) {
            return answer;
        }
        if self.knobs.screen_pin.is_some() {
            match &request {
                Request::ScreenStatus => return Ok(Response::Screen(self.screen_status())),
                Request::ScreenUnlock { pin } => {
                    if self.knobs.screen_pin.as_deref() != Some(pin.expose()) {
                        return Err(ApiError::BadPassphrase);
                    }
                    self.screen_unlocked = true;
                    return Ok(Response::Screen(self.screen_status()));
                }
                Request::ScreenLock => {
                    self.screen_unlocked = false;
                    return Ok(Response::Ok);
                }
                request if Self::changes(request) => self.screen_gate()?,
                _ => {}
            }
        }
        match request {
            Request::ListServices => Ok(Response::Services(self.services.clone())),
            Request::StartService { id } | Request::RestartService { id } => {
                let svc = self
                    .services
                    .iter_mut()
                    .find(|svc| svc.id == id)
                    .ok_or_else(|| ApiError::NotFound(id.clone()))?;
                if svc.state == ServiceState::Locked {
                    return Err(ApiError::Failed(format!("{id} is waiting for the device passphrase")));
                }
                svc.state = ServiceState::Running;
                svc.detail.clear();
                svc.uptime_secs = Some(0);
                Ok(Response::Ok)
            }
            Request::StopService { id } => {
                let svc = self
                    .services
                    .iter_mut()
                    .find(|svc| svc.id == id)
                    .ok_or_else(|| ApiError::NotFound(id.clone()))?;
                svc.state = ServiceState::Stopped;
                svc.detail.clear();
                svc.uptime_secs = None;
                Ok(Response::Ok)
            }
            Request::RemovePackage { package } => {
                // The app goes, with its site, its form and its update. Its data stays, and the
                // sources still offer it.
                let before = self.services.len();
                self.services.retain(|svc| svc.id != package);
                if self.services.len() == before {
                    return Err(ApiError::NotFound(package));
                }
                self.web.sites.retain(|site| site.package != package);
                self.forms.remove(&package);
                self.updates.retain(|item| item.name != package);
                self.owner_views.remove(&package);
                for offered in self.catalog.iter_mut().filter(|offered| offered.id.name == package) {
                    offered.status = PackageStatus::Available;
                }
                Ok(Response::Ok)
            }
            Request::Unlock { passphrase } => {
                if passphrase.expose() == MOCK_PASSPHRASE {
                    self.finish_unlock();
                    Ok(Response::Ok)
                } else {
                    Err(ApiError::BadPassphrase)
                }
            }
            Request::ListReferences { package } => {
                if !self.forms.contains_key(&package) {
                    return Err(ApiError::NotFound(package));
                }
                Ok(Response::References(self.references.iter().filter(|o| o.package != package).cloned().collect()))
            }
            Request::PreviewSetting { package, change } => Ok(Response::SettingPreview(self.preview(&package, &change))),
            Request::SetGrant { grant, approved } => {
                let option = self
                    .references
                    .iter_mut()
                    .find(|o| o.package == grant.provider && o.reference == grant.setting)
                    .ok_or_else(|| ApiError::NotFound(format!("{}.{}", grant.provider, grant.setting)))?;
                if let nodo_api::ReferenceAccess::NeedsGrant { granted, .. } = &mut option.access {
                    *granted = approved;
                }
                Ok(Response::Ok)
            }
            Request::ApplySettings { package, changes } => {
                let form =
                    self.forms.get_mut(&package).ok_or_else(|| ApiError::NotFound(package.clone()))?;
                let clash = SettingInput::Literal(SettingLiteral::Text(s(CLASHING_PORT)));
                if changes.iter().any(|change| change.name == "api_port" && change.value == clash) {
                    return Ok(Response::RolledBack(Rollback {
                        stage: RollbackStage::HealthCheck,
                        reason: format!("listen tcp :{CLASHING_PORT}: bind: address already in use"),
                        recovered: true,
                        recovery_problem: None,
                    }));
                }
                for change in changes {
                    let Some(field) = form.fields.iter_mut().find(|field| field.key == change.name) else {
                        return Err(ApiError::Failed(format!("unknown setting: {}", change.name)));
                    };
                    field.value = match change.value {
                        SettingInput::Secret(_) => FieldValue::SecretSet,
                        SettingInput::Literal(SettingLiteral::Bool(value)) => FieldValue::Bool(value),
                        SettingInput::Literal(SettingLiteral::Int(value)) => FieldValue::Text(value.to_string()),
                        SettingInput::Literal(SettingLiteral::Text(value)) => FieldValue::Text(value),
                        SettingInput::Reference { target, setting } => FieldValue::reference(&target, &setting),
                        SettingInput::Template(parts) => {
                            FieldValue::from_pieces(crate::helper_backend::pieces_of(parts))
                        }
                        // The mock keeps no defaults, so a reset field is simply empty.
                        SettingInput::Reset => match field.kind {
                            FieldKind::Secret => FieldValue::SecretUnset,
                            FieldKind::Toggle => FieldValue::Bool(false),
                            _ => FieldValue::Text(String::new()),
                        },
                    };
                }
                Ok(Response::Ok)
            }
            Request::SetExposure { site, exposure, confirmation } => {
                let owned = self.owned_domains();
                let entry = self
                    .web
                    .sites
                    .iter_mut()
                    .find(|entry| entry.package == site.site || (site.site == "web" && entry.package == site.package))
                    .ok_or_else(|| ApiError::NotFound(format!("{}/{}", site.package, site.site)))?;
                // The helper's rule, so flows that skip the typed host fail here as they would there.
                if exposure.public && !entry.exposure.public {
                    let host = entry.public_host.clone().unwrap_or_default();
                    if confirmation.map(|c| c.typed_host) != Some(host.clone()) {
                        return Err(ApiError::NeedsConfirmation(format!("type {host} exactly to confirm")));
                    }
                    if let Some(stale) = entry.public_aliases.iter().find(|a| !owned.iter().any(|d| nodo_api::host_under(&a.host, d))) {
                        return Err(ApiError::Failed(format!(
                            "{} is not under a domain of a connected provider any more. Remove it, or connect its provider, before going public",
                            stale.host
                        )));
                    }
                }
                entry.exposure = exposure;
                Ok(Response::Ok)
            }
            Request::InitEncryption { passphrase } => {
                if !self.setup_needed {
                    return Err(ApiError::Failed(s("this device is already set up")));
                }
                if passphrase.char_count() < 8 {
                    return Err(ApiError::Failed(s("the passphrase must have at least 8 characters")));
                }
                self.setup_needed = false;
                Ok(Response::Ok)
            }
            Request::OnionStatus => Ok(Response::Onion(self.onion_status())),
            Request::SetNodeOnion { enabled } => {
                if enabled && !self.node_onion.restricted_rpc {
                    return Err(ApiError::Failed(s("cuprated does not say which port serves its restricted RPC")));
                }
                self.node_onion.enabled = enabled;
                self.node_onion.address = enabled.then(|| s("nod…xyz.onion:18081"));
                Ok(Response::Ok)
            }
            Request::ListRollbacks => Ok(Response::Rollbacks(self.rollbacks.clone())),
            Request::WifiStatus | Request::BluetoothStatus if self.knobs.radios_failure.is_some() => {
                Err(ApiError::Failed(self.knobs.radios_failure.clone().unwrap_or_default()))
            }
            Request::WifiStatus => Ok(Response::Wifi(self.wifi.clone())),
            Request::SetWifiEnabled { enabled } => {
                self.wifi.enabled = enabled;
                self.wifi.link = if enabled { nodo_api::WifiLink::Disconnected } else { nodo_api::WifiLink::Off };
                self.wifi.ssid = None;
                self.wifi.address = None;
                self.wifi.signal_dbm = None;
                Ok(Response::Wifi(self.wifi.clone()))
            }
            Request::ScanWifi => {
                if !self.wifi.enabled {
                    return Err(ApiError::Failed(s("Wi-Fi is off. Turn it on first.")));
                }
                Ok(Response::WifiNetworks(self.wifi_networks()))
            }
            Request::JoinWifi(join) => self.join_wifi(join),
            Request::ForgetWifi { ssid } => {
                let before = self.wifi.saved.len();
                self.wifi.saved.retain(|n| n.ssid != ssid);
                if self.wifi.saved.len() == before {
                    return Err(ApiError::NotFound(ssid));
                }
                if self.wifi.ssid.as_deref() == Some(ssid.as_str()) {
                    self.wifi.link = nodo_api::WifiLink::Disconnected;
                    self.wifi.ssid = None;
                    self.wifi.address = None;
                    self.wifi.signal_dbm = None;
                }
                Ok(Response::Wifi(self.wifi.clone()))
            }
            Request::BluetoothStatus => Ok(Response::Bluetooth(self.bluetooth.clone())),
            Request::SetBluetoothEnabled { enabled } => {
                self.bluetooth.enabled = enabled;
                self.bluetooth.powered = enabled;
                Ok(Response::Bluetooth(self.bluetooth.clone()))
            }
            Request::ScanBluetooth => {
                if !self.bluetooth.enabled {
                    return Err(ApiError::Failed(s("Bluetooth is off. Turn it on first.")));
                }
                for device in self.nearby.clone() {
                    if !self.bluetooth.devices.iter().any(|d| d.address == device.address) {
                        self.bluetooth.devices.push(device);
                    }
                }
                Ok(Response::Bluetooth(self.bluetooth.clone()))
            }
            Request::PairBluetooth { address } => {
                let device = self
                    .bluetooth
                    .devices
                    .iter_mut()
                    .find(|d| d.address == address)
                    .ok_or_else(|| ApiError::NotFound(address.clone()))?;
                // The mock pairs at once, as a device without a passkey does.
                device.paired = true;
                device.trusted = true;
                device.connected = true;
                self.bluetooth.pairing =
                    Some(nodo_api::BluetoothPairing { address, stage: nodo_api::PairingStage::Done });
                Ok(Response::Bluetooth(self.bluetooth.clone()))
            }
            Request::ConnectBluetooth { address, connect } => {
                let device = self
                    .bluetooth
                    .devices
                    .iter_mut()
                    .find(|d| d.address == address)
                    .ok_or_else(|| ApiError::NotFound(address.clone()))?;
                device.connected = connect;
                Ok(Response::Bluetooth(self.bluetooth.clone()))
            }
            Request::RemoveBluetooth { address } => {
                let before = self.bluetooth.devices.len();
                self.bluetooth.devices.retain(|d| d.address != address);
                if self.bluetooth.devices.len() == before {
                    return Err(ApiError::NotFound(address));
                }
                Ok(Response::Bluetooth(self.bluetooth.clone()))
            }
            Request::UpdateStatus => Ok(Response::UpdateStatus(nodo_api::UpdateStatus {
                candidates: Vec::new(),
                last_check: None,
                attention: Vec::new(),
                history: self.update_history.clone(),
                next_window: None,
            })),
            Request::RollbackPackage { package, to } => {
                let index = self
                    .rollbacks
                    .iter()
                    .position(|r| r.package == package)
                    .ok_or_else(|| ApiError::Failed(format!("{package} has no earlier version kept")))?;
                let option = self.rollbacks[index].clone();
                if option.previous != to {
                    return Err(ApiError::NeedsConfirmation(format!("{package} would go back to {}", option.previous)));
                }
                if let Some(reason) = option.blocked {
                    return Err(ApiError::Failed(format!("{package} cannot roll back now: {reason}")));
                }
                self.rollbacks.remove(index);
                Ok(Response::UpdateResults(vec![nodo_api::UpdateResult {
                    package,
                    from: option.current,
                    to: option.previous,
                    outcome: nodo_api::UpdateOutcome::Updated,
                    log: Vec::new(),
                }]))
            }
            other => Err(ApiError::NotImplemented(format!("{} in the mock", nodo_api::action_name(&other)))),
        }
    }
}

impl ScreenData for MockBackend {
    fn capabilities(&self) -> Capabilities {
        self.knobs.capabilities
    }

    fn take_refusals(&mut self) -> Vec<ApiError> {
        std::mem::take(&mut self.refused)
    }

    fn backups(&self) -> Result<Vec<nodo_api::BackupInfo>, String> {
        Ok(vec![
            nodo_api::BackupInfo { name: s("nodo-1762560000.nodobak"), size_bytes: 4_812_300, created: 1_762_560_000 },
            nodo_api::BackupInfo { name: s("nodo-1761955200.nodobak"), size_bytes: 4_501_100, created: 1_761_955_200 },
        ])
    }

    fn create_backup(
        &mut self,
        _device_passphrase: Option<&Secret>,
        backup_passphrase: &Secret,
    ) -> Result<nodo_api::BackupCreated, String> {
        self.screen_gate().map_err(|refusal| refusal.to_string())?;
        if backup_passphrase.expose().chars().count() < 12 {
            return Err(s("a backup passphrase needs at least 12 characters"));
        }
        let info = nodo_api::BackupInfo { name: s("nodo-1762646400.nodobak"), size_bytes: 4_900_000, created: 1_762_646_400 };
        Ok(nodo_api::BackupCreated { info, entries: 42, has_device_key: true, missing: Vec::new(), locked: Vec::new() })
    }

    fn inspect_backup(&mut self, name: &str, passphrase: &Secret) -> Result<nodo_api::BackupContents, String> {
        if passphrase.expose() != MOCK_PASSPHRASE {
            return Err(s("the passphrase did not open this backup, or its start is damaged"));
        }
        Ok(nodo_api::BackupContents {
            name: name.to_owned(),
            entries: 42,
            has_device_key: true,
            settings: vec![s("cuprated"), s("moneropay")],
            storage: vec![s("wallet-relay")],
            onion_keys: true,
            services_to_stop: vec![s("moneropay"), s("wallet-relay"), s("tor")],
        })
    }

    fn restore_backup(
        &mut self,
        _name: &str,
        _passphrase: &Secret,
        _new_device_passphrase: Option<&Secret>,
        typed: &str,
    ) -> Result<nodo_api::RestoreReport, String> {
        if typed != nodo_api::RESTORE_WORD {
            return Err(s("type restore to confirm"));
        }
        Ok(nodo_api::RestoreReport {
            restored: vec![s("settings"), s("moneropay settings"), s("wallet-relay storage"), s("Tor onion keys")],
            skipped: vec![s("device key: this device's encrypted storage uses its own key, which was kept")],
            stopped: vec![s("moneropay"), s("wallet-relay"), s("tor")],
            restarted: vec![s("moneropay"), s("wallet-relay"), s("tor")],
        })
    }

    fn usb_drives(&self) -> Result<Vec<nodo_api::UsbDrive>, String> {
        Ok(vec![nodo_api::UsbDrive {
            device: s("sda1"),
            label: Some(s("BACKUP")),
            model: s("SanDisk Ultra Fit"),
            filesystem: Some(s("vfat")),
            size_bytes: 32_008_000_000,
            read_only: false,
            problem: None,
        }])
    }

    fn usb_backups(&self, device: &str) -> Result<nodo_api::UsbBackupList, String> {
        Ok(nodo_api::UsbBackupList {
            device: device.to_owned(),
            backups: vec![nodo_api::BackupInfo {
                name: s("nodo-1762473600.nodobak"),
                size_bytes: 4_655_200,
                created: 1_762_473_600,
            }],
            free_bytes: 30_112_000_000,
            read_only: false,
        })
    }

    fn create_usb_backup(
        &mut self,
        _device: &str,
        device_passphrase: Option<&Secret>,
        backup_passphrase: &Secret,
    ) -> Result<nodo_api::BackupCreated, String> {
        self.create_backup(device_passphrase, backup_passphrase)
    }

    fn inspect_usb_backup(
        &mut self,
        _device: &str,
        name: &str,
        passphrase: &Secret,
    ) -> Result<nodo_api::BackupContents, String> {
        self.inspect_backup(name, passphrase)
    }

    fn restore_usb_backup(
        &mut self,
        _device: &str,
        name: &str,
        passphrase: &Secret,
        new_device_passphrase: Option<&Secret>,
        typed: &str,
    ) -> Result<nodo_api::RestoreReport, String> {
        if let Some(reason) = &self.knobs.restore_failure {
            return Err(reason.clone());
        }
        let report = self.restore_backup(name, passphrase, new_device_passphrase, typed)?;
        self.setup_needed = false;
        Ok(report)
    }

    fn owner_pages(&self) -> Vec<(String, String)> {
        self.owner_views.iter().map(|(package, (title, _))| (package.clone(), title.clone())).collect()
    }

    fn install_bundle(
        &mut self,
        review: &nodo_api::BundleReview,
        answers: Vec<nodo_api::BundleAnswer>,
        data_drive: Vec<String>,
        passphrase: Option<&Secret>,
    ) -> Result<nodo_api::BundleReport, String> {
        if review.needs_passphrase && passphrase.is_none_or(|p| p.expose() != MOCK_PASSPHRASE) {
            return Err(ApiError::BadPassphrase.to_string());
        }
        self.bundle_installs.push((answers, data_drive));
        let mut members = Vec::new();
        for member in &review.members {
            let id = &member.review.package;
            let (state, note) = match &member.installed {
                Some(version) => (nodo_api::StepState::Skipped, format!("{version} is installed already, so it was skipped")),
                None => (nodo_api::StepState::Done, s("installed")),
            };
            if let Some(pkg) = self.catalog.iter_mut().find(|p| &p.id.name == id) {
                pkg.status = PackageStatus::Installed;
            }
            members.push(nodo_api::BundleMemberReport { package: id.clone(), state, note, report: None });
        }
        Ok(nodo_api::BundleReport { package: review.package.clone(), members, problem: None })
    }

    fn owner_page(&mut self, package: &str, passphrase: &Secret) -> Result<nodo_api::OwnerPageView, ApiError> {
        if passphrase.expose() != MOCK_PASSPHRASE {
            return Err(ApiError::BadPassphrase);
        }
        self.owner_views.get(package).map(|(_, view)| view.clone()).ok_or_else(|| ApiError::NotFound(package.to_owned()))
    }

    fn overview(&self) -> Overview {
        Overview {
            node: NodeInfo {
                role: s("monero-daemon"),
                provider: s("cuprated 0.1.0-preview"),
                state: s("syncing 61%"),
                height: s("2,121,400 of 3,478,000"),
                peers: s("32 out, 9 in"),
            },
            device: vec![
                (s("SSD"), s("412 GB of 1.9 TB")),
                (s("System"), s("0.4 GB of 7.6 GB")),
                (s("Memory"), s("6.1 GB of 31 GB")),
                (s("Temp"), s("52 °C")),
                (s("Uptime"), s("3 days")),
            ],
            service_origins: vec![
                (s("cuprated"), s("monero-daemon")),
                (s("tor"), s("system")),
                (s("moneropay"), s("official")),
                (s("wallet-relay"), s("community")),
                (s("bell"), s("community")),
                (s("monerod"), s("official")),
            ],
            drive: self.drive.clone(),
            attention: Vec::new(),
            cpu: Some(nodo_api::CpuStatus { load_average_milli: 1840, cores: 8, temperature_millicelsius: Some(52_000) }),
            restarted: s("Restarted 4 minutes ago"),
            unlock_targets: if self.is_locked() {
                vec![
                    UnlockTarget { name: s("monokulo-pay"), encrypted: true, note: s("Encrypted storage") },
                    UnlockTarget { name: s("wallet-relay"), encrypted: true, note: s("Encrypted storage") },
                    UnlockTarget { name: s("bell"), encrypted: false, note: s("Starts after wallet-relay") },
                ]
            } else {
                Vec::new()
            },
            updates_checked: s("Last checked 2 hours ago"),
            setup_needed: self.setup_needed,
            locked: self.is_locked(),
        }
    }

    fn catalog(&self) -> Vec<PackageSummary> {
        self.catalog.clone()
    }

    fn package_detail(&self, id: &PackageId) -> Option<PackageDetail> {
        let summary = self.catalog.iter().find(|pkg| &pkg.id == id)?;
        let name = &summary.id.name;
        let (about, license, public_settings, encrypted) = if name == "moneropay" {
            (
                s("Payment gateway for Monero. Creates invoices and reports payments through a local API."),
                s("MIT"),
                vec![s("moneropay.api_url")],
                true,
            )
        } else {
            (summary.description.join(" "), s("MIT"), Vec::new(), matches!(name.as_str(), "wallet-relay" | "monokulo-pay"))
        };
        Some(PackageDetail {
            id: id.clone(),
            installed: summary.status != PackageStatus::Available,
            signature_verified: true,
            about,
            about_hint: None,
            version: summary.version.clone(),
            size: summary.size.clone(),
            license,
            needs: summary.needs.clone(),
            public_settings,
            asks: vec![
                (s("Runs as"), format!("its own user, _{name}")),
                (s("Sandbox"), s("Only its own data and declared paths")),
                (s("Local network"), s("Reach daemon RPC on this device")),
                (s("Incoming ports"), s("5000, local network only")),
                (s("Internet"), s("None")),
            ],
            encrypted_storage: encrypted,
        })
    }

    fn install_gate(&self, id: &PackageId) -> InstallGate {
        let version = self
            .catalog
            .iter()
            .find(|pkg| &pkg.id == id)
            .map_or_else(|| s("0.0.0"), |pkg| pkg.version.clone());
        match id.name.as_str() {
            "fast-sync-helper" => InstallGate::Rejected(RejectionData {
                id: id.clone(),
                version,
                violations: vec![
                    Violation { passed: false, rule: s("Runs a setup script as root"), evidence: s("./INSTALL") },
                    Violation {
                        passed: false,
                        rule: s("Writes outside its own folder"),
                        evidence: s("/etc/cron.d/fast-sync-helper"),
                    },
                    Violation { passed: false, rule: s("Tries to replace a system package"), evidence: s("glibc 2.42") },
                    Violation {
                        passed: true,
                        rule: s("Signature matches the feed's key"),
                        evidence: s("A valid signature shows who published it, not that it is safe."),
                    },
                ],
            }),
            "zmq-indexer" => InstallGate::MissingCapability(CapabilityData {
                id: id.clone(),
                version,
                message: s("zmq-indexer needs ZMQ. Your current node, cuprated, does not provide it."),
                current_node: s("cuprated"),
                alternative_node: s("monerod"),
                matrix: vec![
                    (s("daemon-rpc"), true, true),
                    (s("zmq"), false, true),
                    (s("i2p"), false, true),
                    (s("Synced on this device"), true, false),
                ],
                compatible_note: s("none found in your feeds"),
                switch_note: s("about 300 GB more and a full sync"),
            }),
            name if self.bundles.contains_key(name) => InstallGate::Bundle(self.bundles[name].clone()),
            _ => InstallGate::Review(sample_review(id, &version)),
        }
    }

    fn start_install(
        &mut self,
        id: &PackageId,
        approval: Option<&nodo_api::PermissionApproval>,
        _passphrase: Option<&Secret>,
        _data_drive: Option<bool>,
    ) -> Result<InstallSnapshot, String> {
        self.screen_gate().map_err(|refusal| refusal.to_string())?;
        let version = self
            .catalog
            .iter()
            .find(|pkg| &pkg.id == id)
            .map(|pkg| pkg.version.clone())
            .ok_or_else(|| format!("unknown package {}", id.name))?;
        // The helper's rule: an install quotes the review it follows, or nothing installs.
        let approval = approval.ok_or("Review what the package asks for first.")?;
        let pkgver = format!("{}-{version}", id.name);
        if approval.pkgver != pkgver {
            return Err(format!("Not installed: the approval was for {}, not {pkgver}", approval.pkgver));
        }
        let fails = id.name == "paywall-relay";
        if !self.knobs.capabilities.install_progress {
            // As the helper does: one request that answers once the install is over.
            return Ok(self.finish_install(id, &version, fails));
        }
        let mut snapshot = install_snapshot(id, &version, 0);
        snapshot.can_cancel = self.knobs.capabilities.cancel_install;
        self.job = Some(InstallJob { snapshot: snapshot.clone(), current: 0, polls: 0, fails_at_end: fails });
        Ok(snapshot)
    }

    fn poll_install(&mut self) -> Option<InstallSnapshot> {
        if !self.knobs.capabilities.install_progress {
            return None;
        }
        let job = self.job.as_mut()?;
        if job.snapshot.outcome != InstallOutcome::InProgress {
            return Some(job.snapshot.clone());
        }
        job.polls += 1;
        if job.polls < POLLS_PER_STEP {
            return Some(job.snapshot.clone());
        }
        job.polls = 0;
        job.current += 1;
        let (id, version, current, fails) =
            (job.snapshot.id.clone(), job.snapshot.version.clone(), job.current, job.fails_at_end);
        let mut snapshot = if current == INSTALL_STEPS {
            self.finish_install(&id, &version, fails)
        } else {
            install_snapshot(&id, &version, current)
        };
        snapshot.can_cancel = snapshot.outcome == InstallOutcome::InProgress && self.knobs.capabilities.cancel_install;
        if let Some(job) = self.job.as_mut() {
            job.snapshot = snapshot.clone();
        }
        Some(snapshot)
    }

    fn cancel_install(&mut self) -> Option<InstallSnapshot> {
        if !self.knobs.capabilities.cancel_install {
            return None;
        }
        let mut snapshot = self.job.take()?.snapshot;
        snapshot.outcome = InstallOutcome::Cancelled;
        Some(snapshot)
    }

    fn feeds(&self) -> Vec<Feed> {
        self.feeds.clone()
    }

    fn probe_feed(&self, address: &str) -> Result<FeedProbe, String> {
        if !address.starts_with("https://") {
            return Err(s("A feed address must start with https://"));
        }
        let name = address.trim_end_matches('/').rsplit('/').next().unwrap_or_default();
        let name = name.strip_suffix("-feed").unwrap_or(name);
        if name.is_empty() || address.contains("unreachable") {
            return Err(s("No feed answered at that address."));
        }
        Ok(FeedProbe {
            name: s(name),
            label: String::new(),
            address: s(address),
            packages: 9,
            signed: true,
            fingerprint: s("SHA256:c41e 8d07 2fa9 66b3 19e0 75cd 0b42 e8a1"),
        })
    }

    fn trust_feed(&mut self, probe: &FeedProbe) -> Result<(), String> {
        self.screen_gate().map_err(|refusal| refusal.to_string())?;
        if self.feeds.iter().any(|feed| feed.name == probe.name) {
            return Err(format!("A feed named {} already exists.", probe.name));
        }
        let label = Some(probe.label.trim()).filter(|label| !label.is_empty());
        if let Some(label) = label {
            self.label_free(None, label)?;
        }
        self.feeds.push(Feed {
            name: probe.name.clone(),
            label: label.map(str::to_owned),
            packages: probe.packages,
            key_state: KeyState::Pinned,
            checked: s("just now"),
            status: FeedStatus::Healthy,
            address: probe.address.clone(),
            fingerprint: probe.fingerprint.clone(),
            added: s("7 November 2026"),
            installed_from: Vec::new(),
        });
        Ok(())
    }

    fn refresh_feeds(&mut self) -> Result<(), String> {
        self.knobs.feeds_failure.clone().map_or(Ok(()), Err)?;
        self.read_feeds();
        Ok(())
    }

    fn toggle_feed(&mut self, name: &str) -> Result<(), String> {
        self.screen_gate().map_err(|refusal| refusal.to_string())?;
        self.knobs.feeds_failure.clone().map_or(Ok(()), Err)?;
        // The helper's words, from helper_manage::toggle_feed.
        let feed = self
            .feeds
            .iter_mut()
            .find(|feed| feed.name == name)
            .ok_or_else(|| format!("there is no source called {name}"))?;
        feed.status = match feed.status {
            FeedStatus::Disabled => FeedStatus::Healthy,
            _ => FeedStatus::Disabled,
        };
        Ok(())
    }

    fn remove_feed(&mut self, name: &str) -> Result<(), String> {
        self.screen_gate().map_err(|refusal| refusal.to_string())?;
        self.knobs.feeds_failure.clone().map_or(Ok(()), Err)?;
        if !self.feeds.iter().any(|feed| feed.name == name) {
            // What the helper answers for a feed it does not have.
            return Err(ApiError::NotFound(format!("feed {name}")).to_string());
        }
        self.feeds.retain(|feed| feed.name != name);
        Ok(())
    }

    fn rename_feed(&mut self, name: &str, label: Option<&str>) -> Result<(), String> {
        self.screen_gate().map_err(|refusal| refusal.to_string())?;
        self.knobs.feeds_failure.clone().map_or(Ok(()), Err)?;
        if !self.feeds.iter().any(|feed| feed.name == name) {
            return Err(ApiError::NotFound(format!("feed {name}")).to_string());
        }
        if let Some(label) = label {
            self.label_free(Some(name), label)?;
        }
        if let Some(feed) = self.feeds.iter_mut().find(|feed| feed.name == name) {
            feed.label = label.map(str::to_owned);
        }
        Ok(())
    }

    fn key_change(&self, feed: &str) -> Option<KeyChange> {
        let entry = self.feeds.iter().find(|entry| entry.name == feed)?;
        (entry.key_state == KeyState::Changed).then(|| KeyChange {
            feed: s(feed),
            trusted: entry.fingerprint.clone(),
            now_signing: s("SHA256:e93a 17c0 5bd2 80f4 1a6c 39e7 42db a106"),
            affected: vec![
                (s("hash-tools 1.3.0"), s("Keeps running. No updates.")),
                (s("peer-map 0.9.1"), s("Keeps running. No updates.")),
            ],
        })
    }

    fn trust_new_key(&mut self, change: &KeyChange, typed: &str) -> Result<(), String> {
        self.screen_gate().map_err(|refusal| refusal.to_string())?;
        let feed = change.feed.as_str();
        if typed != feed {
            return Err(format!("Type {feed} exactly to trust its new key."));
        }
        let change = self.key_change(feed).ok_or_else(|| format!("{feed} has no pending key change"))?;
        if let Some(entry) = self.feeds.iter_mut().find(|entry| entry.name == feed) {
            entry.fingerprint = change.now_signing;
            entry.key_state = KeyState::Pinned;
            entry.status = FeedStatus::Healthy;
        }
        Ok(())
    }

    fn settings_form(&self, package: &str) -> Option<SettingsForm> {
        self.forms.get(package).cloned()
    }

    /// The helper's own explanation: it names no field to blame.
    fn explain_rollback(&self, package: &str, reason: &str) -> RollbackExplanation {
        crate::helper_backend::rollback_explanation(package, reason)
    }

    fn updates(&self) -> Vec<UpdateItem> {
        self.updates.clone()
    }

    fn check_updates(&mut self) -> CheckReport {
        let system = self.knobs.system_check_failure.clone().map_or(Ok(()), Err);
        if let Some(failure) = self.knobs.feeds_failure.clone() {
            return CheckReport { apps: Err(failure), system };
        }
        // As the helper does: every source is read again first, and one that cannot be read is
        // marked with its problem while the check goes on with the others.
        self.read_feeds();
        // What an unreadable source published stays unseen until it can be read.
        let unreadable = &self.knobs.unreadable_feeds;
        let (unseen, mut found): (Vec<UpdateItem>, Vec<UpdateItem>) = std::mem::take(&mut self.published)
            .into_iter()
            .partition(|item| unreadable.iter().any(|(name, _)| *name == item.source));
        self.published = unseen;
        self.updates.append(&mut found);
        CheckReport { apps: Ok(()), system }
    }

    fn update_review(&self, name: &str) -> Option<ReviewData> {
        let item = self.updates.iter().find(|item| item.name == name)?;
        let UpdateNote::NewPermission(permission) = &item.note else {
            return None;
        };
        let id = PackageId::new("community", name);
        let mut review = sample_review(&id, &item.to);
        review.asks.retain(|ask| ask.level == AskLevel::Caution && ask.text == *permission);
        Some(review)
    }

    fn apply_updates(&mut self, names: &[String], approvals: &[(String, nodo_api::PermissionApproval)]) -> UpdateReport {
        let mut results = Vec::new();
        let mut failure = None;
        for name in names {
            let Some(item) = self.updates.iter().find(|item| &item.name == name).cloned() else {
                continue;
            };
            let approved = approvals.iter().any(|(n, _)| n == name);
            let refusal = self.knobs.update_refusals.iter().find(|(n, _)| n == name).map(|(_, r)| r.clone());
            if let Some(reason) = refusal {
                // Refused before anything changed, as nodo-helper's prepare step does: no
                // rollback to report, and nothing held.
                results.push(UpdateResult {
                    name: name.clone(),
                    applied: false,
                    version: format!("still on {}", item.from),
                    note: reason,
                });
            } else if matches!(item.note, UpdateNote::NewPermission(_)) && !approved {
                // The helper's refusal, from nodo-helper's updates.rs.
                results.push(UpdateResult {
                    name: name.clone(),
                    applied: false,
                    version: format!("still on {}", item.from),
                    note: s("it asks for new permissions, which need your approval"),
                });
            } else if name == "moneropay" {
                results.push(UpdateResult {
                    name: name.clone(),
                    applied: false,
                    version: format!("still on {}", item.from),
                    note: format!("{} rolled back", item.to),
                });
                failure = Some(UpdateFailure {
                    name: name.clone(),
                    headline: format!("moneropay {} failed its health check", item.to),
                    kept_version: item.from.clone(),
                    restored: format!("Version {} and its data were restored.", item.from),
                    running: true,
                    log_line: s("database migration 14: table \"invoices\" already exists"),
                    reason: s("moneropay did not pass its health check: connection refused"),
                    verdict: s("This looks like a package problem. Your settings were not the cause."),
                });
            } else {
                let note = if item.note == UpdateNote::RestartNeeded {
                    s("Applied, restart when ready")
                } else {
                    s("Applied")
                };
                results.push(UpdateResult { name: name.clone(), applied: true, version: item.to, note });
                self.updates.retain(|entry| &entry.name != name);
            }
        }
        // Successes first, so the rollback that needs a decision sits next to its explanation.
        results.sort_by_key(|result| !result.applied);
        UpdateReport { results, failure }
    }

    fn apply_updates_with_passphrase(
        &mut self,
        names: &[String],
        approvals: &[(String, nodo_api::PermissionApproval)],
        passphrase: &Secret,
    ) -> UpdateReport {
        self.calls.push(Request::ApplyUpdatesWithPassphrase {
            updates: Vec::new(),
            passphrase: nodo_api::Secret::new(passphrase.expose()),
        });
        if passphrase.expose() != MOCK_PASSPHRASE {
            let results = names
                .iter()
                .map(|name| UpdateResult {
                    name: name.clone(),
                    applied: false,
                    version: String::new(),
                    note: s("that passphrase did not unlock this device"),
                })
                .collect();
            return UpdateReport { results, failure: None };
        }
        self.apply_updates(names, approvals)
    }

    fn set_held(&mut self, name: &str, held: bool) -> Result<(), String> {
        self.screen_gate().map_err(|refusal| refusal.to_string())?;
        // As with the helper, an app with no update waiting has nothing to hold.
        if let Some(item) = self.updates.iter_mut().find(|item| item.name == name) {
            item.held = held;
            if held {
                item.note = UpdateNote::Skipped;
                item.preselected = false;
            } else if item.note == UpdateNote::Skipped {
                item.note = UpdateNote::Ready;
            }
        }
        Ok(())
    }

    fn auto_update(&self) -> AutoUpdatePrefs {
        self.auto_update.clone()
    }

    fn save_auto_update(&mut self, prefs: &AutoUpdatePrefs) -> Result<(), String> {
        self.screen_gate().map_err(|refusal| refusal.to_string())?;
        let mut saved = prefs.clone();
        saved.next_run = next_run(&saved.frequency, &saved.window_start);
        self.auto_update = saved;
        Ok(())
    }

    fn copy_report(&mut self, subject: &str) -> Result<String, String> {
        if !self.knobs.capabilities.copy_report {
            // The helper's answer, from HelperBackend::copy_report.
            return Err(s("Copying reports is not available yet."));
        }
        Ok(format!("Mock device: the {subject} report was not copied anywhere."))
    }

    fn logs(&self, source: &str) -> LogView {
        let info = |text: &str| LogLine { kind: LogKind::Info, text: s(text) };
        let error = |text: &str| LogLine { kind: LogKind::Error, text: s(text) };
        let bell_failing = self.is_locked();
        match source {
            "bell" if bell_failing => LogView {
                lines: vec![
                    info("14:02:11 INFO  starting version 1.2.0"),
                    info("14:02:11 INFO  reading /etc/bell/config.toml"),
                    info("14:02:12 INFO  connecting to wallet-relay"),
                    error("14:02:17 ERROR connection refused: wallet-relay is locked"),
                    info("14:02:17 INFO  exiting with status 1"),
                    LogLine { kind: LogKind::Marker, text: s("── restarted by supervisor, attempt 3 ──") },
                    info("14:02:47 INFO  starting version 1.2.0"),
                    info("14:02:48 INFO  connecting to wallet-relay"),
                    error("14:02:53 ERROR connection refused: wallet-relay is locked"),
                    info("14:02:53 INFO  exiting with status 1"),
                ],
                suggestion: vec![
                    s("bell depends on wallet-relay, which is locked."),
                    s("Unlock the device. bell will start automatically."),
                ],
                suggestion_hint: Some(Hint::Unlock),
            },
            "moneropay" => LogView {
                lines: vec![
                    info("14:01:02 INFO  starting version 2.7.0"),
                    info("14:01:03 INFO  listening on 127.0.0.1:5000"),
                    info("14:01:03 INFO  daemon rpc reachable at 127.0.0.1:18081"),
                ],
                suggestion: Vec::new(),
                suggestion_hint: None,
            },
            other => LogView {
                lines: vec![
                    info(&format!("14:00:01 INFO  {other} log start")),
                    info(&format!("14:00:02 INFO  {other} running normally")),
                ],
                suggestion: Vec::new(),
                suggestion_hint: None,
            },
        }
    }

    fn log_sources(&self) -> Vec<String> {
        let mut sources: Vec<String> = ["cuprated", "bell", "moneropay", "tor", "wallet-relay"]
            .iter()
            .filter(|id| self.services.iter().any(|svc| svc.id == **id))
            .map(|id| s(id))
            .collect();
        sources.push(s("System"));
        sources.push(s("Updates"));
        sources
    }

    fn drive_action(&mut self, action: DriveAction) -> Result<Document, String> {
        self.screen_gate().map_err(|refusal| refusal.to_string())?;
        match action {
            DriveAction::Retry => {
                if self.drive.is_some() {
                    Err(s("Mount failed: structure needs cleaning"))
                } else {
                    Ok(Document { title: s("Retry mount"), lines: vec![s("The drive is mounted.")] })
                }
            }
            DriveAction::ReadOnlyCheck => Ok(Document {
                title: s("Read-only drive check"),
                lines: vec![
                    s("xfs_repair -n /dev/nvme0n1p1"),
                    s("Phase 1: found the superblock"),
                    s("Phase 2: the log needs replaying"),
                    s("No changes were made."),
                ],
            }),
            DriveAction::Repair => {
                self.drive = None;
                self.services = sample_services();
                Ok(Document {
                    title: s("Repair finished"),
                    lines: vec![s("The filesystem was repaired and mounted at /media/monero.")],
                })
            }
            DriveAction::Diagnostics => Ok(Document {
                title: s("Diagnostics"),
                lines: vec![
                    s("nvme0n1: 1.9 TB, SMART passed"),
                    s("nvme0n1p1: label NODO_BLOCKCHAIN, xfs"),
                    s("/media/monero: not mounted"),
                    s("kernel: XFS (nvme0n1p1): Corruption of in-memory data detected"),
                ],
            }),
        }
    }

    fn web(&self) -> WebOverview {
        self.web.clone()
    }

    fn providers(&self) -> Result<Vec<Provider>, String> {
        match &self.knobs.providers_failure {
            Some(reason) => Err(reason.clone()),
            None => Ok(sample_providers()),
        }
    }

    fn connected_providers(&self) -> Vec<ConnectedProvider> {
        // Which apps use each domain follows from the sites, as the helper works it out.
        let mut connected = self.connected.clone();
        for provider in &mut connected {
            for domain in &mut provider.domains {
                domain.used_by = self
                    .web
                    .sites
                    .iter()
                    .filter(|site| site.exposure.public && domain.held_by.is_none())
                    .filter(|site| {
                        let mut hosts = site.public_host.iter().chain(site.public_aliases.iter().map(|a| &a.host));
                        hosts.any(|h| nodo_api::host_under(h, &domain.name))
                    })
                    .map(|site| site.package.clone())
                    .collect();
            }
        }
        connected
    }

    fn add_provider(
        &mut self,
        provider: &str,
        domain: Option<&str>,
        api_key: &Secret,
        secret_key: &Secret,
    ) -> Result<ConnectedProvider, String> {
        self.screen_gate().map_err(|refusal| refusal.to_string())?;
        if self.key_locked {
            return Err(self.refuse("unlock the device to store DNS credentials").to_string());
        }
        let entry = sample_providers().into_iter().find(|p| p.name == provider).ok_or_else(|| format!("{provider} is not a known provider"))?;
        if api_key.is_empty() || (entry.fields.len() > 1 && secret_key.is_empty()) {
            return Err(format!("Paste the key from {provider}."));
        }
        let names: Vec<String> = match (entry.lists_domains, domain) {
            (true, _) => vec![s("example.org"), s("myshop.net")],
            (false, Some(domain)) if domain.contains('.') => vec![domain.to_lowercase()],
            (false, _) => return Err(format!("{provider} can't list your domains, so type the domain to use")),
        };
        let held = |name: &str| self.connected.iter().find(|p| p.domains.iter().any(|d| d.name == name)).map(|p| p.name.clone());
        let domains = names.iter().map(|name| ConnectedDomain { name: name.clone(), used_by: Vec::new(), held_by: held(name) }).collect();
        let kind = provider.to_lowercase().replace([' ', '.'], "");
        let id = (1..).map(|n| if n == 1 { kind.clone() } else { format!("{kind}-{n}") }).find(|id| !self.connected.iter().any(|p| &p.id == id)).unwrap_or(kind);
        // The hint as the helper makes it: the ends of an identifier, the last four of a lone token.
        let shown: Vec<char> = api_key.expose().trim().chars().collect();
        let tail: String = shown[shown.len().saturating_sub(4)..].iter().collect();
        let hint = if entry.fields.len() > 1 && shown.len() >= 24 {
            format!("{}…{tail}", shown[..8].iter().collect::<String>())
        } else if shown.len() >= 16 {
            format!("…{tail}")
        } else {
            s("…")
        };
        let added = ConnectedProvider {
            id,
            name: s(provider),
            domains,
            lists_domains: entry.lists_domains,
            problem: None,
            key: entry.fields.first().map(|field| (field.clone(), hint)),
            checked: Some(s("Just now")),
            blocked: Vec::new(),
        };
        self.connected.push(added.clone());
        self.sync_web_domain();
        Ok(added)
    }

    fn remove_provider(&mut self, id: &str) -> Result<(), String> {
        self.screen_gate().map_err(|refusal| refusal.to_string())?;
        let provider = self.connected_providers().into_iter().find(|p| p.id == id).ok_or_else(|| format!("no connected provider is called {id}"))?;
        let used: Vec<String> = provider.domains.iter().flat_map(|d| d.used_by.clone()).collect();
        if !used.is_empty() {
            return Err(format!("{} serves {}. Take those sites off the internet first", provider.name, used.join(", ")));
        }
        self.connected.retain(|p| p.id != id);
        self.sync_web_domain();
        Ok(())
    }

    fn refresh_provider(&mut self, id: &str) -> Result<ConnectedProvider, String> {
        // The helper cannot open a sealed key while the device is locked.
        if self.key_locked {
            return Err(ApiError::Locked("unlock the device to use the DNS provider".to_owned()).to_string());
        }
        self.connected_providers().into_iter().find(|p| p.id == id).ok_or_else(|| format!("no connected provider is called {id}"))
    }

    fn save_acme(&mut self, settings: &nodo_api::AcmeSettingsInput) -> Result<(), String> {
        if settings.email.as_deref().is_some_and(|e| !e.contains('@')) {
            return Err(s("that email address is not valid"));
        }
        if let Some(domain) = &settings.local_domain {
            if !self.web.acme.dns01 {
                return Err(s("local names under your domain need certificates through your DNS provider"));
            }
            if !self.under_a_domain(domain) {
                return Err(s("local names must be under one of your domains"));
            }
        }
        let acme = &mut self.web.acme;
        acme.email = settings.email.clone().unwrap_or_default();
        acme.staging = settings.staging;
        acme.local_domain = settings.local_domain.clone();
        for site in &mut self.web.sites {
            site.local_url = match &settings.local_domain {
                Some(domain) => format!("https://{}.{domain}", site.package),
                None => format!("https://{}.local", site.package),
            };
        }
        Ok(())
    }

    fn save_dns01(&mut self, first: &Secret, second: &Secret) -> Result<(), String> {
        if first.is_empty() || second.is_empty() {
            return Err(s("Enter both the API key and the secret."));
        }
        self.web.acme.dns01_stored = true;
        Ok(())
    }

    fn check_local_names(&mut self) -> Result<Vec<nodo_api::LocalNameCheck>, String> {
        let Some(domain) = self.web.acme.local_domain.clone() else {
            return Ok(Vec::new());
        };
        let address = self.web.acme.local_address.clone().unwrap_or_default();
        Ok(self
            .web
            .sites
            .iter()
            .filter(|site| site.exposure.local)
            .map(|site| nodo_api::LocalNameCheck {
                host: format!("{}.{domain}", site.package),
                address: address.clone(),
                published: vec![address.clone()],
                resolves_to: vec![address.clone()],
                verdict: nodo_api::LocalNameVerdict::Resolves,
                explanation: format!("{}.{domain} resolves to {address} on this network.", site.package),
            })
            .collect())
    }

    fn reachability(&mut self, site: &str) -> Reachability {
        let attempt = self.reach_attempts.entry(s(site)).or_insert(0);
        *attempt += 1;
        let attempt = *attempt;
        if site == "monokulo-pay" {
            return Reachability::Cgnat {
                wan_address: s("100.72.14.9"),
                wan_range: s("100.64.0.0/10"),
                internet_address: s("203.0.113.42"),
            };
        }
        let host = self
            .web
            .sites
            .iter()
            .find(|entry| entry.package == site)
            .and_then(|entry| entry.public_host.clone())
            .unwrap_or_default();
        // The first attempt fails so the port forwarding guidance can be seen; "check again" passes.
        let ports_open = attempt > 1 || site != "shop";
        reachability_checks(&host, ports_open)
    }

    fn set_public_host(&mut self, site: &str, host: &str, aliases: &[PublicAlias], confirm_added: &[String]) -> Result<(), String> {
        self.screen_gate().map_err(|refusal| refusal.to_string())?;
        if !self.under_a_domain(host) {
            return Err(s("The address must be under one of your domains."));
        }
        // From here the helper's rules (exposure.rs set_public_host), in its words.
        if !nodo_api::valid_public_host(host) {
            return Err(s("the host must be a full lowercase domain name, such as shop.example.com"));
        }
        let entry = self.web.sites.iter().find(|entry| entry.package == site).ok_or_else(|| format!("unknown site {site}"))?;
        if entry.exposure.public && entry.public_host.as_deref() != Some(host) {
            return Err(s("take the site off its public address before changing the host"));
        }
        if entry.exposure.public {
            let unconfirmed: Vec<&str> = aliases
                .iter()
                .map(|alias| alias.host.as_str())
                .filter(|name| !entry.public_aliases.iter().any(|old| old.host == *name))
                .filter(|name| !confirm_added.iter().any(|confirmed| confirmed == name))
                .collect();
            if !unconfirmed.is_empty() {
                return Err(format!(
                    "the site is public, so {} would go on the internet at once: confirm adding it",
                    unconfirmed.join(", ")
                ));
            }
        }
        let owned = self.owned_domains();
        let taken: Vec<(String, String)> = self
            .web
            .sites
            .iter()
            .filter(|other| other.package != site)
            .flat_map(|other| {
                other.public_host.iter().cloned().chain(other.public_aliases.iter().map(|a| a.host.clone())).map(|h| (h, other.package.clone()))
            })
            .collect();
        nodo_api::check_aliases(host, aliases, &owned, &taken)?;
        let entry = self.web.sites.iter_mut().find(|entry| entry.package == site).ok_or_else(|| format!("unknown site {site}"))?;
        entry.public_host = Some(s(host));
        entry.public_aliases = aliases.to_vec();
        Ok(())
    }

    fn set_public_access(&mut self, site: &str, access: &PublicAccess) -> Result<(), String> {
        self.screen_gate().map_err(|refusal| refusal.to_string())?;
        if access.require_password && !self.knobs.capabilities.site_password {
            // The helper's answer, from HelperBackend::set_public_access.
            return Err(s("A password in front of a site is not available yet. Turn it off to go public."));
        }
        if self.knobs.fail_public_access {
            return Err(s("Could not apply the site's protections."));
        }
        self.public_access.insert(s(site), access.clone());
        Ok(())
    }

    fn ssh_keys(&self) -> Result<Vec<nodo_api::SshKey>, String> {
        Ok(self.ssh_keys.clone())
    }

    fn add_ssh_key(&mut self, line: &str) -> Result<(), String> {
        self.screen_gate().map_err(|refusal| refusal.to_string())?;
        let mut fields = line.split_whitespace();
        let (Some(algorithm), Some(data)) = (fields.next(), fields.next()) else {
            return Err(s("that is not a single public key line"));
        };
        if !algorithm.starts_with("ssh-") && !algorithm.starts_with("ecdsa-") {
            return Err(s("the line must start with a key type such as ssh-ed25519"));
        }
        self.ssh_keys.push(nodo_api::SshKey {
            algorithm: algorithm.to_owned(),
            fingerprint: format!("SHA256:{}", data.chars().rev().take(43).collect::<String>()),
            comment: fields.collect::<Vec<_>>().join(" "),
        });
        Ok(())
    }

    fn remove_ssh_key(&mut self, fingerprint: &str) -> Result<(), String> {
        self.screen_gate().map_err(|refusal| refusal.to_string())?;
        if self.ssh_keys.len() <= 1 {
            return Err(s("this is the only key that can log in. Add another before removing it"));
        }
        self.ssh_keys.retain(|key| key.fingerprint != fingerprint);
        Ok(())
    }

    /// Only what the helper can give; everything else says it is not available, as there.
    fn document(&self, kind: &DocKind) -> Document {
        match kind {
            DocKind::AutoUpdateHistory => Document {
                title: s("Auto-update history"),
                lines: vec![
                    s("3 November 03:12  moneropay 2.6.9 → 2.7.0  applied"),
                    s("26 October 03:08  monokulo-pay 1.3.2 → 1.4.0  applied"),
                ],
            },
            DocKind::FeedPackages(name) => Document {
                title: format!("Packages in {name}"),
                lines: vec![s("hash-tools"), s("peer-map"), s("block-stats")],
            },
            other => crate::helper_backend::unavailable_document(other),
        }
    }
}

fn sample_services() -> Vec<ServiceStatus> {
    vec![
        running("cuprated", 2 * 86400 + 5 * 3600 + 120),
        running("tor", 3 * 3600 + 12 * 60),
        running("moneropay", 45 * 60),
        service("wallet-relay", ServiceState::Locked, "storage needs unlocking"),
        service("bell", ServiceState::Failed, "restarted 3 times"),
        service("monerod", ServiceState::Stopped, "alternative node"),
    ]
}

fn summary(
    feed: &str,
    name: &str,
    status: PackageStatus,
    (version, size): (&str, &str),
    tagline: &str,
    description: &[&str],
    needs: Vec<Need>,
) -> PackageSummary {
    PackageSummary {
        id: PackageId::new(feed, name),
        status,
        version: s(version),
        size: s(size),
        tagline: s(tagline),
        description: description.iter().map(|line| s(line)).collect(),
        needs,
        bundle: None,
    }
}

fn sample_catalog() -> Vec<PackageSummary> {
    use PackageStatus::{Available, Installed};
    let rpc = || vec![need("daemon-rpc", Some("from cuprated"))];
    let mut catalog = vec![
        summary(
            "official",
            "moneropay",
            Available,
            ("2.7.0", "14 MB"),
            "Payment gateway for Monero",
            &["Payment gateway for Monero.", "Runs against your local node."],
            vec![need("daemon-rpc", Some("from cuprated")), need("wallet-rpc", Some("installed with this package"))],
        ),
        summary("official", "cuprated", Installed, ("0.1.0", "38 MB"), "Monero node in Rust", &["The default Monero node."], vec![]),
        summary("official", "monerod", Available, ("0.18.4", "62 MB"), "The reference Monero node", &["The alternative Monero node."], vec![]),
        summary("official", "tor", Installed, ("0.4.8", "9 MB"), "Onion routing", &["Provides onion addresses."], vec![]),
        summary("official", "wallet-rpc", Available, ("0.18.4", "21 MB"), "Wallet RPC server", &["Wallet RPC for local packages."], rpc()),
        summary(
            "monokulo",
            "monokulo-pay",
            Installed,
            ("1.4.0", "11 MB"),
            "Accept payments from your node",
            &["Accept payments from your node."],
            rpc(),
        ),
        summary("monokulo", "bell", Installed, ("1.2.0", "3 MB"), "Alerts when a wallet receives", &["Alerts when a wallet receives funds."], rpc()),
        summary("monokulo", "node-exporter", Available, ("1.1.0", "6 MB"), "Node metrics, Monokulo build", &["Node metrics for local dashboards."], rpc()),
        summary(
            "community",
            "paywall-relay",
            Available,
            ("0.3.1", "5 MB"),
            "Pay-to-use relay access",
            &["Pay-to-use relay access."],
            rpc(),
        ),
        summary("community", "wallet-relay", Installed, ("0.4.2", "7 MB"), "Relay for remote wallets", &["Relay for remote wallets."], rpc()),
        summary("community", "fast-sync-helper", Available, ("1.0.0", "2 MB"), "Claims to speed up sync", &["Claims to speed up sync."], vec![]),
        summary(
            "community",
            "zmq-indexer",
            Available,
            ("0.8.0", "8 MB"),
            "Indexes blocks over ZMQ",
            &["Indexes blocks over ZMQ."],
            vec![Need { name: s("zmq"), met: false, source: Some(s("not provided by cuprated")) }],
        ),
        summary("community", "node-exporter", Available, ("0.9.0", "6 MB"), "Node metrics, community build", &["Node metrics for local dashboards."], rpc()),
    ];
    // Filler brings each feed up to the count the Feeds screen shows.
    for (feed, count, start) in [("official", 7, 1), ("monokulo", 3, 8), ("community", 18, 11)] {
        for number in start..start + count {
            let name = format!("sample-tool-{number:02}");
            catalog.push(summary(feed, &name, Available, ("1.0.0", "1 MB"), "Sample package", &["Sample package."], vec![]));
        }
    }
    catalog.sort_by_key(|pkg| match pkg.id.feed.as_str() {
        "official" => 0,
        "monokulo" => 1,
        _ => 2,
    });
    catalog
}

fn sample_review(id: &PackageId, version: &str) -> ReviewData {
    let ask = |level, text: &str, note: &str| Ask { level, text: s(text), note: s(note) };
    let third_party = id.feed != "official" && id.feed != "monokulo";
    let mut asks = vec![
        ask(AskLevel::Normal, "Use its own user and data folder", "Standard"),
        ask(AskLevel::Normal, "Read monero-daemon.public_rpc_url", "Public setting"),
        ask(AskLevel::Normal, "Reach daemon RPC on this device", "Local only"),
    ];
    if id.name == "wallet-relay" {
        asks.extend([
            ask(AskLevel::Caution, "Accept connections on port 18120", "Reachable from your network"),
            ask(AskLevel::Caution, "Connect out to any internet address", "Broad access"),
            ask(AskLevel::Encrypted, "Keep data in encrypted storage", "Locks at reboot"),
        ]);
    }
    ReviewData {
        id: id.clone(),
        version: s(version),
        third_party,
        guarantees: vec![
            s("Cannot read other packages' data or secrets"),
            s("Cannot run setup scripts as root or replace system packages"),
        ],
        // What the helper's review carries, which the install must quote back.
        approval: Some(nodo_api::PermissionApproval {
            pkgver: format!("{}-{version}", id.name),
            permissions: asks.iter().map(|ask| ask.text.clone()).collect(),
        }),
        asks,
        needs_passphrase: false,
        first_install: true,
        data_drive_present: true,
    }
}

/// The install steps with everything before `working` done. `working == steps.len()` is finished.
pub fn install_snapshot(id: &PackageId, version: &str, working: usize) -> InstallSnapshot {
    let name = &id.name;
    let plan = [
        ("Download package", "14 MB".to_owned()),
        ("Verify feed signature", format!("{} key", id.feed)),
        ("Check package contents", s("no root scripts, paths allowed")),
        ("Install files", format!("/opt/nodo/apps/{name}")),
        ("Create sandbox and firewall rules", String::new()),
        ("Set up encrypted storage", String::new()),
        ("Configure settings", String::new()),
        ("Start and run health check", String::new()),
    ];
    let steps = plan
        .into_iter()
        .enumerate()
        .map(|(index, (step, note))| InstallStep {
            name: s(step),
            note,
            state: match index.cmp(&working) {
                std::cmp::Ordering::Less => StepState::Done,
                std::cmp::Ordering::Equal => StepState::Working,
                std::cmp::Ordering::Greater => StepState::Pending,
            },
        })
        .collect();
    InstallSnapshot {
        id: id.clone(),
        version: s(version),
        steps,
        details: if working >= 4 {
            vec![
                format!("created user _{name}"),
                format!("sandbox allows /var/lib/apps/{name}"),
                format!("firewall allows _{name} to 127.0.0.1:18081"),
                s("checking rules before loading them"),
            ]
        } else {
            vec![s("fetching and checking the package")]
        },
        outcome: InstallOutcome::InProgress,
        // Only a backend that can cancel sets this, as `MockBackend::start_install` does.
        can_cancel: false,
    }
}

fn sample_feeds() -> Vec<Feed> {
    let feed = |name: &str, packages, key_state, status, address: &str, fingerprint: &str, from: &[&str]| Feed {
        name: s(name),
        label: None,
        packages,
        key_state,
        checked: s("2 hours ago"),
        status,
        address: s(address),
        fingerprint: s(fingerprint),
        added: s("12 October 2026"),
        installed_from: from.iter().map(|name| s(name)).collect(),
    };
    vec![
        feed(
            "official",
            12,
            KeyState::BuiltIn,
            FeedStatus::Healthy,
            "https://feeds.monokulo.example/official",
            "SHA256:2d7c 11ab 54ef 09c3 7e18 b460 91fa cd32",
            &["cuprated", "tor", "moneropay"],
        ),
        feed(
            "monokulo",
            6,
            KeyState::Pinned,
            FeedStatus::Healthy,
            "https://github.com/example/monokulo-feed",
            "SHA256:7f3a 91c2 0e4d b856 4c11 de90 aa72 3b6f",
            &["monokulo-pay", "bell"],
        ),
        feed(
            "community",
            23,
            KeyState::Pinned,
            FeedStatus::Healthy,
            "https://github.com/example/community-feed",
            "SHA256:5a02 cc71 e83d 1f96 2b4e 70ad 39c8 f115",
            &["wallet-relay"],
        ),
        feed(
            "old-tools",
            4,
            KeyState::Changed,
            FeedStatus::Blocked,
            "https://github.com/example/old-tools-feed",
            "SHA256:08bd 42f1 a7c3 91de 66e0 d214 f8a9 03c7",
            &["hash-tools", "peer-map"],
        ),
        feed(
            "experiments",
            3,
            KeyState::Pinned,
            FeedStatus::Unreachable(s("unreachable since yesterday")),
            "https://github.com/example/experiments-feed",
            "SHA256:b19e 6604 d2fa 87c1 3e50 ac97 12db 4e68",
            &[],
        ),
    ]
}

fn sample_forms() -> HashMap<String, SettingsForm> {
    let field = |key: &str, label: &str, help: &str, requirement: &str, kind, value| Field {
        key: s(key),
        label: s(label),
        help: s(help),
        requirement: s(requirement),
        required: requirement.starts_with("Required"),
        kind,
        value,
    };
    let levels = || vec![s("error"), s("warn"), s("info"), s("debug")];
    let moneropay = SettingsForm {
        package: s("moneropay"),
        fields: vec![
            field(
                "daemon_rpc",
                "Daemon RPC",
                "The node this package talks to.",
                "Required. Expects a URL.",
                FieldKind::Url,
                FieldValue::Text(s("http://127.0.0.1:18081")),
            ),
            field(
                "api_port",
                "API port",
                "Port for the local payment API.",
                "Required. Provided by the package.",
                FieldKind::Port,
                FieldValue::Text(s("5000")),
            ),
            field(
                "log_level",
                "Log level",
                "How much the service writes to its log.",
                "Optional. Defaults to info.",
                FieldKind::Choice(levels()),
                FieldValue::Text(s("info")),
            ),
            field(
                "payment_address",
                "Payment address",
                "Where received funds are sent.",
                "Required. Provided by the package.",
                FieldKind::MoneroAddress,
                FieldValue::Text(sample_address()),
            ),
            field(
                "webhook_secret",
                "Webhook secret",
                "Signs the webhooks this package sends.",
                "Optional. Never shown after saving.",
                FieldKind::Secret,
                FieldValue::SecretSet,
            ),
            field(
                "allow_lan",
                "Allow LAN access",
                "Lets other devices on your network reach the API.",
                "Optional.",
                FieldKind::Toggle,
                FieldValue::Bool(true),
            ),
        ],
        public_settings: vec![s("moneropay.api_url")],
    };
    let wallet_relay = SettingsForm {
        package: s("wallet-relay"),
        fields: vec![
            field(
                "relay_port",
                "Relay port",
                "Port remote wallets connect to.",
                "Required.",
                FieldKind::Port,
                FieldValue::Text(s("18120")),
            ),
            field(
                "log_level",
                "Log level",
                "How much the service writes to its log.",
                "Optional. Defaults to info.",
                FieldKind::Choice(levels()),
                FieldValue::Text(s("info")),
            ),
        ],
        public_settings: Vec::new(),
    };
    HashMap::from([(s("moneropay"), moneropay), (s("wallet-relay"), wallet_relay)])
}

/// What the mock's other apps offer to reference, as the helper's `ListReferences` lists it.
pub fn sample_reference_options() -> Vec<nodo_api::ReferenceOption> {
    use nodo_api::{ReferenceAccess, ReferenceOption as Option_, SettingKind};
    let public = |package: &str, reference: &str, label: &str, help: &str, kind: SettingKind, value: &str| Option_ {
        package: s(package),
        reference: s(reference),
        label: s(label),
        help: s(help),
        kind,
        access: ReferenceAccess::Public { value: Some(s(value)) },
    };
    let int = || SettingKind::Int { min: Some(1), max: Some(65535) };
    vec![
        public("cuprated", "rpc_url", "RPC address", "Where it answers RPC", SettingKind::Url, "http://127.0.0.1:18081"),
        public("cuprated", "rpc_host", "RPC host", "Address it answers RPC on", SettingKind::Text, "127.0.0.1"),
        public("cuprated", "rpc_port", "RPC port", "RPC port", int(), "18081"),
        public(
            "cuprated",
            "network",
            "Network",
            "Mainnet or testnet",
            SettingKind::Choice(vec![s("mainnet"), s("testnet")]),
            "mainnet",
        ),
        public("wallet-rpc", "url", "Wallet RPC", "Where the wallet answers", SettingKind::Url, "http://127.0.0.1:34512"),
        public("wallet-rpc", "port", "Wallet RPC port", "Port the wallet answers on", int(), "34512"),
        Option_ {
            package: s("cuprated"),
            reference: s("rpc_password"),
            label: s("RPC password"),
            help: s("Password for the unrestricted RPC"),
            kind: SettingKind::Secret,
            access: ReferenceAccess::NeedsGrant { secret: true, granted: false },
        },
    ]
}

/// The same list as the screens use it.
pub fn sample_references() -> ReferenceList {
    crate::helper_backend::reference_list(sample_reference_options())
}

impl MockBackend {
    /// A preview the way the helper makes one: each reference resolves when an app offers it,
    /// needs approval when locked, and is not installed otherwise.
    fn preview(&self, package: &str, change: &nodo_api::SettingChange) -> nodo_api::SettingPreview {
        use nodo_api::{ImpliedAccess, ReferenceAccess, ReferenceCheck, ReferenceStatus, TemplatePart};
        let parts = match &change.value {
            SettingInput::Reference { target, setting } => {
                vec![TemplatePart::Reference { target: target.clone(), setting: setting.clone() }]
            }
            SettingInput::Template(parts) => parts.clone(),
            SettingInput::Literal(SettingLiteral::Text(text)) => vec![TemplatePart::Text(text.clone())],
            _ => Vec::new(),
        };
        let mut resolved = String::new();
        let mut references = Vec::new();
        let mut new_dependencies = Vec::new();
        let mut new_access = Vec::new();
        for part in parts {
            match part {
                TemplatePart::Text(text) => resolved.push_str(&text),
                TemplatePart::Reference { target, setting } => {
                    let option = self.references.iter().find(|o| o.package == target && o.reference == setting);
                    let status = match option.map(|o| &o.access) {
                        Some(ReferenceAccess::Public { value }) => {
                            resolved.push_str(value.as_deref().unwrap_or_default());
                            ReferenceStatus::Ok { provider: target.clone(), value: value.clone() }
                        }
                        Some(ReferenceAccess::NeedsGrant { granted: true, secret }) => ReferenceStatus::Ok {
                            provider: target.clone(),
                            value: (!secret).then(String::new),
                        },
                        Some(ReferenceAccess::NeedsGrant { secret, .. }) => {
                            ReferenceStatus::NeedsGrant { provider: target.clone(), setting: setting.clone(), secret: *secret }
                        }
                        None if self.references.iter().any(|o| o.package == target) => {
                            ReferenceStatus::NoSuchSetting { provider: target.clone() }
                        }
                        None => ReferenceStatus::NotInstalled,
                    };
                    if matches!(status, ReferenceStatus::Ok { .. }) && target != package && !new_dependencies.contains(&target) {
                        new_dependencies.push(target.clone());
                        if target == "cuprated" {
                            new_access.push(ImpliedAccess { provider: target.clone(), what: s("port 18081/tcp") });
                        }
                    }
                    references.push(ReferenceCheck { target, setting, status });
                }
            }
        }
        let broken = references.iter().any(|r| !matches!(r.status, ReferenceStatus::Ok { .. }));
        nodo_api::SettingPreview {
            resolved: (!broken).then_some(resolved),
            problem: broken.then(|| s("A reference does not resolve.")),
            references,
            new_dependencies,
            new_access,
        }
    }
}

fn sample_updates() -> Vec<UpdateItem> {
    vec![
        UpdateItem {
            name: s("moneropay"),
            from: s("2.7.0"),
            to: s("2.7.1"),
            source: s("official"),
            third_party: false,
            note: UpdateNote::Ready,
            held: false,
            preselected: true,
            grows: None,
        },
        UpdateItem {
            name: s("system base"),
            from: s("2026.11"),
            to: s("2026.12"),
            source: s("tested snapshot"),
            third_party: false,
            note: UpdateNote::RestartNeeded,
            held: false,
            preselected: true,
            grows: None,
        },
        UpdateItem {
            name: s("wallet-relay"),
            from: s("0.4.2"),
            to: s("0.5.0"),
            source: s("community"),
            third_party: true,
            note: UpdateNote::NewPermission(s("Connect out to any internet address")),
            held: false,
            preselected: false,
            grows: None,
        },
        UpdateItem {
            name: s("cuprated"),
            from: s("0.1.0"),
            to: s("0.2.0"),
            source: s("official"),
            third_party: false,
            note: UpdateNote::Skipped,
            held: true,
            preselected: false,
            grows: None,
        },
    ]
}

fn next_run(frequency: &str, start: &str) -> String {
    if frequency == "Daily" {
        format!("Next run tonight at {start}")
    } else {
        format!("Next run Sunday at {start}")
    }
}

fn sample_auto_update() -> AutoUpdatePrefs {
    let enabled = |name: &str, source: &str, note: &str| AutoUpdateEntry {
        enabled: true,
        ..AutoUpdateEntry::new(name, source, false, note)
    };
    AutoUpdatePrefs {
        frequency: s("Daily"),
        frequencies: vec![s("Daily"), s("Weekly")],
        window_start: s("03:00"),
        window_end: s("05:00"),
        next_run: next_run("Daily", "03:00"),
        packages: vec![
            enabled("moneropay", "official", "Last updated 4 days ago"),
            enabled("cuprated", "official", "Node restarts, dependents wait"),
            enabled("monokulo-pay", "monokulo", "Last updated 12 days ago"),
            AutoUpdateEntry::new("wallet-relay", "community", true, ""),
            AutoUpdateEntry::new("system base", "official", false, "Off means notify only"),
        ],
    }
}

fn sample_web() -> WebOverview {
    let site = |package: &str, exposure, onion: &str, host: Option<&str>, locked| Site {
        package: s(package),
        exposure,
        local_url: format!("https://{package}.local"),
        onion_url: s(onion),
        public_host: host.map(s),
        public_aliases: Vec::new(),
        locked,
        rate_limit_unenforced: false,
        local_waiting: false,
    };
    WebOverview {
        sites: vec![
            site(
                "shop",
                Exposure { local: true, onion: true, public: true },
                "http://abc…xyz.onion",
                Some("shop.example.com"),
                false,
            ),
            site(
                "monokulo-pay",
                Exposure { local: true, onion: true, public: false },
                "http://def…uvw.onion",
                Some("pay.example.com"),
                false,
            ),
            site(
                "moneropay",
                Exposure { local: true, onion: false, public: false },
                "http://ghi…rst.onion",
                Some("moneropay.example.com"),
                false,
            ),
            site("wallet-relay", Exposure::default(), "http://jkl…opq.onion", None, true),
        ]
        .into_iter()
        .map(|mut site| {
            // The shop answers at the bare domain too, sending visitors on to its own address.
            if site.package == "shop" {
                site.public_aliases = vec![PublicAlias { host: s("example.com"), mode: nodo_api::AliasMode::Redirect }];
            }
            site
        })
        .collect(),
        domain: s("example.com"),
        provider: s("Porkbun"),
        certificates: s("✓ Renew in 61 days"),
        public_ip: s("203.0.113.42"),
        dns_matches: true,
        dns_changed: s("3 days ago"),
        reachable: true,
        local_problem: None,
        local_remedy: None,
        local_records_note: None,
        trust_url: Some(s("http://nodo.local")),
        certs: sample_certs(),
        acme: AcmeView {
            email: s("me@example.com"),
            staging: false,
            test_server: None,
            dns01: true,
            challenge: s("DNS-01 through Porkbun"),
            dns01_fields: Vec::new(),
            dns01_stored: false,
            local_domain: None,
            local_address: Some(s("192.168.1.60")),
            local_ca: Some(s("3F:9A:21:C4:7E:05:B8:D2:61:4A:93:0C:EE:17:5B:28:A6:D9:40:7F:12:C3:8B:65:E0:94:2D:71:BC:58:0A:F6")),
        },
        dns_problems: vec![],
    }
}

fn sample_certs() -> Vec<CertRow> {
    let local = |site: &str| CertRow {
        site: s(site),
        host: format!("{site}.local"),
        kind: CertKind::LocalInternal,
        state: nodo_api::CertState::Valid,
        issuer: s("this device's local CA"),
        days_left: Some(6),
        renewed: Some(s("18 hours ago")),
        challenge: None,
        problem: None,
        problem_detail: None,
    };
    vec![
        CertRow {
            site: s("shop"),
            host: s("shop.example.com"),
            kind: CertKind::Public,
            state: nodo_api::CertState::Valid,
            issuer: s("Let's Encrypt (R11)"),
            days_left: Some(61),
            renewed: Some(s("29 days ago")),
            challenge: Some(s("DNS-01")),
            problem: None,
            problem_detail: None,
        },
        local("shop"),
        local("monokulo-pay"),
        local("moneropay"),
    ]
}

fn sample_providers() -> Vec<Provider> {
    use Capability::{Account, Limited, NoApi, PortsNeeded, Yes};
    let provider = |name: &str, ddns, https, instructions: String| Provider {
        name: s(name),
        dynamic_dns: ddns,
        https_without_ports: https,
        instructions,
        fields: vec![s("api_key"), s("secret_key")],
        dns01_note: None,
        lists_domains: !matches!(name, "GoDaddy" | "Namecheap" | "IONOS"),
    };
    let keys = |name: &str| format!("Create an API key in your {name} account, then enable API access for this domain.");
    let account = |name: &str| {
        format!("{name} only allows API access on some accounts. Create a key, then run the test to see if yours can.")
    };
    let unsupported = |name: &str| format!("{name} has no DNS API, so Monokulo cannot manage records there.");
    vec![
        provider("Porkbun", Yes, Yes, keys("Porkbun")),
        provider("Cloudflare", Yes, Yes, keys("Cloudflare")),
        provider("GoDaddy", Account, Account, account("GoDaddy")),
        provider("Namecheap", Account, Account, account("Namecheap")),
        provider("IONOS", Yes, Yes, keys("IONOS")),
        provider("Gandi", Yes, Yes, keys("Gandi")),
        provider("Name.com", Yes, Yes, keys("Name.com")),
        provider("Alibaba Cloud", Yes, Yes, keys("Alibaba Cloud")),
        provider(
            "Hostinger",
            Limited,
            PortsNeeded,
            s("Hostinger's API covers basic records only, so ports 80 and 443 must be open for HTTPS."),
        ),
        provider("Hover", NoApi, NoApi, unsupported("Hover")),
        provider("Squarespace", NoApi, NoApi, unsupported("Squarespace")),
    ]
}

pub fn sample_drive_failure() -> DriveFailure {
    let check = |state, text: &str, note: &str| Check { state, text: s(text), note: s(note) };
    DriveFailure {
        message: s("The SSD labelled NODO_BLOCKCHAIN is not mounted at /media/monero. cuprated will not start, so chain data cannot fill the system disk."),
        checks: vec![
            check(CheckState::Passed, "NVMe drive detected", "nvme0n1, 1.9 TB"),
            check(CheckState::Passed, "Partition found", "NODO_BLOCKCHAIN, xfs"),
            check(CheckState::Failed, "Mount failed", "structure needs cleaning"),
        ],
        waiting: s("moneropay, wallet-relay, bell. They start after the node returns."),
    }
}

pub fn reachability_checks(host: &str, ports_open: bool) -> Reachability {
    let check = |state, text: &str, note: &str| Check { state, text: s(text), note: s(note) };
    let port = |port: u16| {
        if ports_open {
            check(CheckState::Passed, &format!("Port {port} is reachable from outside"), "Reachable")
        } else {
            check(CheckState::Failed, &format!("Port {port} is not reachable from outside"), "Timed out")
        }
    };
    Reachability::Checked {
        checks: vec![
            check(CheckState::Passed, "Domain and API key work", "example.com"),
            check(CheckState::Passed, "Public IP found", "203.0.113.42"),
            check(CheckState::Passed, "Router has a real public IP", "No CGNAT detected"),
            check(CheckState::Passed, "Temporary DNS record works", "Removed after this check"),
            port(80),
            port(443),
        ],
        router: (!ports_open).then(|| RouterHelp {
            admin_page: s("http://192.168.1.1"),
            forward_http: s("to 192.168.1.50:80"),
            forward_https: s("to 192.168.1.50:443"),
            device_ip: s("192.168.1.50"),
        }),
        plan: ports_open.then(|| PublicPlan {
            url: format!("https://{host}"),
            host: s(host),
            dns_record: format!("{host}  A  203.0.113.42"),
            firewall: s("Opens 80 and 443"),
        }),
        manual: Vec::new(),
    }
}

fn member_review(package: &str, permissions: &[&str], encrypted: bool, bundle: Option<u32>) -> nodo_api::InstallReview {
    let permissions: Vec<String> = permissions.iter().map(|p| s(p)).collect();
    nodo_api::InstallReview {
        feed: s("pingers"),
        package: s(package),
        pkgver: format!("{package}-1.0.0_1"),
        added: permissions.clone(),
        permissions,
        first_install: true,
        encrypted_storage: encrypted,
        needs_passphrase: encrypted,
        bundle,
        data_drive_present: true,
    }
}

/// A suite like Pingers: three apps and the head, two questions (one a secret) and a grant.
pub fn sample_bundle_review() -> nodo_api::BundleReview {
    let member = |review| nodo_api::BundleMember { review, installed: None };
    nodo_api::BundleReview {
        feed: s("pingers"),
        package: s("pingers"),
        members: vec![
            member(member_review("pingers-push-relay", &["connects to the internet", "serves the site 'push'"], true, None)),
            member(member_review("pingers-map-host", &["serves the site 'maps'", "keeps its data unencrypted"], false, None)),
            member(member_review("pingers-server", &["serves the site 'api'", "uses pingers-push-relay"], true, None)),
            member(member_review(
                "pingers",
                &[
                    "sets up pingers-push-relay with it",
                    "sets up pingers-map-host with it",
                    "sets up pingers-server with it",
                    "lets pingers-server read the setting server_credential of pingers-push-relay",
                ],
                false,
                Some(3),
            )),
        ],
        grants: vec![nodo_api::BundleGrant {
            grant: nodo_api::SettingGrant {
                consumer: s("pingers-server"),
                provider: s("pingers-push-relay"),
                setting: s("server_credential"),
            },
            text: s("pingers-server may read the setting server_credential of pingers-push-relay"),
        }],
        asks: vec![
            nodo_api::BundleAsk {
                package: s("pingers-push-relay"),
                setting: s("domain"),
                label: s("Your domain"),
                help: s("The Pingers sites are named under it: pingers., ohttp., push. and maps."),
                secret: false,
                skipped: false,
            },
            nodo_api::BundleAsk {
                package: s("pingers-push-relay"),
                setting: s("fcm_service_account"),
                label: s("Firebase service account"),
                help: s("Paste the JSON key file. It is sealed on this device and never shown again."),
                secret: true,
                skipped: false,
            },
        ],
        data_drive: vec![s("pingers-map-host")],
        data_drive_present: true,
        needs_passphrase: true,
    }
}

fn owner_check(label: &str, state: nodo_api::OwnerCheckState, detail: &str) -> nodo_api::OwnerCheck {
    nodo_api::OwnerCheck { label: s(label), state, detail: (!detail.is_empty()).then(|| s(detail)) }
}

/// A setup page like Pingers': one step done, one with a problem, one to do with a QR code.
pub fn sample_owner_page() -> nodo_api::OwnerPageView {
    use nodo_api::{OwnerCheckState as C, OwnerItem as I, OwnerStepState as St};
    nodo_api::OwnerPageView {
        package: s("pingers"),
        title: s("Pingers setup"),
        intro: Some(s("Four sites, then the phones. Each step checks itself when you press r.")),
        steps: vec![
            nodo_api::OwnerStep {
                title: s("Put the sites online"),
                state: St::Done,
                items: vec![
                    I::Site(nodo_api::SiteFacts {
                        package: s("pingers-server"),
                        site: s("api"),
                        host: Some(s("pingers.example.com")),
                        suggested: false,
                        public: true,
                        records: vec![nodo_api::DnsRecord {
                            kind: s("A"),
                            name: s("pingers"),
                            zone: s("example.com"),
                            value: s("203.0.113.5"),
                        }],
                        automatic_dns: Some(s("Porkbun")),
                        checks: vec![
                            owner_check("Online on the internet", C::Ok, ""),
                            owner_check("Name points here", C::Ok, "pingers.example.com resolves to 203.0.113.5"),
                            owner_check("Certificate", C::Ok, "Valid until 2027-02-19"),
                        ],
                    }),
                    I::Service { package: s("pingers-server"), check: owner_check("pingers-server is running", C::Ok, "") },
                ],
            },
            nodo_api::OwnerStep {
                title: s("Back up the device key"),
                state: St::Problem,
                items: vec![I::Backup {
                    check: owner_check(
                        "Backup with the device key",
                        C::Failed,
                        "The newest backup does not hold the device key. Make one in System › Backups.",
                    ),
                }],
            },
            nodo_api::OwnerStep {
                title: s("Connect the phones"),
                state: St::Todo,
                items: vec![
                    I::Text(s("Build the app with this server address, then scan the code with each phone.")),
                    I::Value { label: s("PINGERS_SERVER_HOST"), value: s("https://pingers.example.com") },
                    I::Qr { label: s("Scan with the phone's camera"), data: s("https://pingers.example.com/j#s1Xk3") },
                    I::Check(owner_check("A phone joined", C::Waiting, "")),
                ],
            },
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_counts_match_the_design() {
        let catalog = sample_catalog();
        assert_eq!(catalog.len(), 41);
        assert_eq!(catalog.iter().filter(|pkg| pkg.id.feed == "official").count(), 12);
        assert_eq!(catalog.iter().filter(|pkg| pkg.id.feed == "monokulo").count(), 6);
        assert_eq!(catalog.iter().filter(|pkg| pkg.id.feed == "community").count(), 23);
    }

    #[test]
    fn unsupported_providers_are_exactly_hover_and_squarespace() {
        let unsupported: Vec<String> =
            sample_providers().into_iter().filter(|p| !p.is_supported()).map(|p| p.name).collect();
        assert_eq!(unsupported, ["Hover", "Squarespace"]);
    }

    #[test]
    fn unlock_only_accepts_the_mock_passphrase() {
        let mut mock = MockBackend::new();
        assert_eq!(
            mock.call(Request::Unlock { passphrase: nodo_api::Secret::new("wrong") }),
            Err(ApiError::BadPassphrase)
        );
        assert!(mock.is_locked());
        assert_eq!(mock.call(Request::Unlock { passphrase: nodo_api::Secret::new(MOCK_PASSPHRASE) }), Ok(Response::Ok));
        assert!(!mock.is_locked());
    }
}
