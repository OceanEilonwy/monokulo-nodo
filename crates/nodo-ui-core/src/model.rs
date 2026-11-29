//! Screen data that `nodo-api` does not carry yet, behind the `ScreenData` trait.
//!
//! `nodo-api` stays small and only has services, unlock, settings and exposure. Everything else a
//! screen shows comes through this trait. `MockBackend` implements it today, and each method is a
//! candidate `nodo_api::Request` for the real helper.

use nodo_api::{Exposure, SettingInput, SettingLiteral, SiteId};

use crate::secret::Secret;

/// A count with its noun, singular for one: "1 package", "3 packages". Nouns here are regular.
pub fn counted(n: u64, noun: &str) -> String {
    if n == 1 {
        format!("1 {noun}")
    } else {
        format!("{n} {noun}s")
    }
}

/// Two feeds can publish the same name, so a package is only identified by the pair.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PackageId {
    pub feed: String,
    pub name: String,
}

impl PackageId {
    pub fn new(feed: &str, name: &str) -> Self {
        Self { feed: feed.to_owned(), name: name.to_owned() }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackageStatus {
    Installed,
    Available,
    UpdateReady,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Need {
    pub name: String,
    pub met: bool,
    pub source: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageSummary {
    pub id: PackageId,
    pub status: PackageStatus,
    pub version: String,
    pub size: String,
    pub tagline: String,
    pub description: Vec<String>,
    pub needs: Vec<Need>,
    /// How many other apps installing it sets up, for a bundle head the helper has seen.
    pub bundle: Option<u32>,
}

/// What the owner can do about what a notice, an error or a description says.
///
/// The core's words never name a key or a button, since each interface has its own. Where a
/// message points at something to do, it carries one of these beside its text, and an interface
/// says how in its own words (the terminal names the key), offers it its own way, or shows the
/// text alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hint {
    /// Unlock the device with its passphrase.
    Unlock,
    /// Turn on the radio the message is about.
    TurnOn,
    /// Look for Wi-Fi networks in range.
    ScanWifi,
    /// Look for Bluetooth devices in their pairing mode.
    ScanBluetooth,
    /// Look for USB drives again.
    LookForDrives,
    /// Start the install: the package is downloaded and checked, and what it asks for is shown
    /// before anything is installed.
    Install,
    /// Open the details of the domain provider the message is about, which say why some of its
    /// domains cannot be used yet.
    ProviderDetails,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageDetail {
    pub id: PackageId,
    pub installed: bool,
    pub signature_verified: bool,
    pub about: String,
    /// What `about` points at, when it says what to do next.
    pub about_hint: Option<Hint>,
    pub version: String,
    pub size: String,
    pub license: String,
    pub needs: Vec<Need>,
    pub public_settings: Vec<String>,
    pub asks: Vec<(String, String)>,
    /// Encrypted storage opens with the single device passphrase; there is no per-package one.
    pub encrypted_storage: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AskLevel {
    Normal,
    Caution,
    Encrypted,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ask {
    pub level: AskLevel,
    pub text: String,
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewData {
    pub id: PackageId,
    pub version: String,
    pub third_party: bool,
    pub asks: Vec<Ask>,
    pub guarantees: Vec<String>,
    /// What confirming approves, quoted back to the helper, which installs only if the package
    /// still asks for exactly this.
    pub approval: Option<nodo_api::PermissionApproval>,
    /// Its encrypted storage is new, so confirming asks for the device passphrase.
    pub needs_passphrase: bool,
    /// Whether this is a first install (not an update or reinstall).
    pub first_install: bool,
    /// Whether the device's data drive is connected and mounted.
    pub data_drive_present: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Violation {
    pub passed: bool,
    pub rule: String,
    pub evidence: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RejectionData {
    pub id: PackageId,
    pub version: String,
    pub violations: Vec<Violation>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapabilityData {
    pub id: PackageId,
    pub version: String,
    pub message: String,
    pub current_node: String,
    pub alternative_node: String,
    /// Capability name, then whether the current and the alternative node provide it.
    pub matrix: Vec<(String, bool, bool)>,
    pub compatible_note: String,
    pub switch_note: String,
}

/// What must happen before a package can install. Only `Review` leads to an install, and the
/// rejected case deliberately has no override.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallGate {
    Review(ReviewData),
    Rejected(RejectionData),
    MissingCapability(CapabilityData),
    /// A suite of apps installed together: the head and every app it sets up.
    Bundle(nodo_api::BundleReview),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepState {
    Done,
    Working,
    Pending,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallStep {
    pub name: String,
    pub note: String,
    pub state: StepState,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallOutcome {
    InProgress,
    Succeeded,
    /// The install was undone, and the text says why.
    Failed(String),
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use = "an install's snapshot says how it went, which the owner must be told"]
pub struct InstallSnapshot {
    pub id: PackageId,
    pub version: String,
    pub steps: Vec<InstallStep>,
    pub details: Vec<String>,
    pub outcome: InstallOutcome,
    /// Whether the backend can stop this install part way. The helper installs in one request
    /// and cannot, so the page offers no cancel for it.
    pub can_cancel: bool,
}

impl InstallSnapshot {
    /// What the page shows from the moment Install is confirmed until the backend first reports:
    /// the helper only answers once the whole install is done, minutes later.
    pub fn starting(id: &PackageId, version: &str) -> Self {
        Self {
            id: id.clone(),
            version: version.to_owned(),
            steps: Vec::new(),
            details: Vec::new(),
            outcome: InstallOutcome::InProgress,
            can_cancel: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyState {
    BuiltIn,
    Pinned,
    Changed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FeedStatus {
    Healthy,
    Blocked,
    Unreachable(String),
    Disabled,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Feed {
    /// What the device knows the feed by: installed apps and a changed key refer to it.
    pub name: String,
    /// The name the owner gave it, shown in place of `name`.
    pub label: Option<String>,
    pub packages: u32,
    pub key_state: KeyState,
    pub checked: String,
    pub status: FeedStatus,
    pub address: String,
    pub fingerprint: String,
    pub added: String,
    pub installed_from: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FeedProbe {
    pub name: String,
    /// The name the owner gives the feed as they add it. Blank keeps `name`.
    pub label: String,
    pub address: String,
    pub packages: u32,
    pub signed: bool,
    pub fingerprint: String,
}

impl Feed {
    /// The feed's name on screen: the owner's, or else its address.
    pub fn shown(&self) -> &str {
        self.label.as_deref().unwrap_or_else(|| self.address.trim_start_matches("https://"))
    }
}

impl FeedProbe {
    /// The name the feed will be shown by once added: the owner's, or else its address.
    pub fn shown(&self) -> &str {
        let label = self.label.trim();
        if label.is_empty() { self.address.trim_start_matches("https://") } else { label }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyChange {
    pub feed: String,
    pub trusted: String,
    pub now_signing: String,
    pub affected: Vec<(String, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FieldKind {
    Url,
    Port,
    Text,
    Number { min: Option<i64>, max: Option<i64> },
    Choice(Vec<String>),
    MoneroAddress,
    Secret,
    Toggle,
}

impl FieldKind {
    /// Whether the field can take a value picked from another app. A secret is never public, and
    /// a toggle or a choice is quicker to set by hand, so those three offer no picker.
    pub fn takes_reference(&self) -> bool {
        matches!(self, Self::Url | Self::Port | Self::Text | Self::Number { .. } | Self::MoneroAddress)
    }
}

/// One piece of a value that mixes typed text and references to other apps' settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Piece {
    Text(String),
    /// `$(app.setting)`. `setting` is the name the reference uses: the public name, or the
    /// setting's own name for one read through a grant.
    Ref { app: String, setting: String },
}

/// Pieces with adjacent text merged and empty text dropped, so equal values compare equal.
pub fn tidy(pieces: Vec<Piece>) -> Vec<Piece> {
    let mut out: Vec<Piece> = Vec::new();
    for piece in pieces {
        match (out.last_mut(), piece) {
            (_, Piece::Text(text)) if text.is_empty() => {}
            (Some(Piece::Text(last)), Piece::Text(text)) => last.push_str(&text),
            (_, piece) => out.push(piece),
        }
    }
    out
}

/// The references in pieces, in order.
pub fn refs(pieces: &[Piece]) -> Vec<(&str, &str)> {
    pieces
        .iter()
        .filter_map(|piece| match piece {
            Piece::Ref { app, setting } => Some((app.as_str(), setting.as_str())),
            Piece::Text(_) => None,
        })
        .collect()
}

/// A setting's value. A stored secret is only ever known as set or unset, so the backend's real
/// value never enters this process. `NewSecret` holds what the user has just typed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FieldValue {
    Text(String),
    /// Text and references together, or one reference. Always holds at least one reference.
    Pieces(Vec<Piece>),
    Bool(bool),
    SecretUnset,
    SecretSet,
    NewSecret(Secret),
}

impl FieldValue {
    /// The value for pieces: plain text when no reference is left.
    pub fn from_pieces(pieces: Vec<Piece>) -> Self {
        let pieces = tidy(pieces);
        if refs(&pieces).is_empty() {
            Self::Text(
                pieces
                    .into_iter()
                    .map(|piece| match piece {
                        Piece::Text(text) => text,
                        Piece::Ref { .. } => String::new(),
                    })
                    .collect(),
            )
        } else {
            Self::Pieces(pieces)
        }
    }

    pub fn reference(app: &str, setting: &str) -> Self {
        Self::Pieces(vec![Piece::Ref { app: app.to_owned(), setting: setting.to_owned() }])
    }

    /// The value as pieces, for the editor. Secrets and switches have none.
    pub fn pieces(&self) -> Option<Vec<Piece>> {
        match self {
            Self::Text(text) => Some(if text.is_empty() { Vec::new() } else { vec![Piece::Text(text.clone())] }),
            Self::Pieces(pieces) => Some(pieces.clone()),
            _ => None,
        }
    }

    /// The typed form sent to the helper. Typed text is always a literal, even if it looks like
    /// `$(...)`: references are separate pieces, and the helper escapes text pieces. Stored
    /// secrets have no wire form; callers only send changes.
    pub fn to_input(&self) -> Option<SettingInput> {
        match self {
            Self::Text(text) => Some(SettingInput::Literal(SettingLiteral::Text(text.clone()))),
            Self::Pieces(pieces) => match pieces.as_slice() {
                [Piece::Ref { app, setting }] => {
                    Some(SettingInput::Reference { target: app.clone(), setting: setting.clone() })
                }
                _ => Some(SettingInput::Template(
                    pieces
                        .iter()
                        .map(|piece| match piece {
                            Piece::Text(text) => nodo_api::TemplatePart::Text(text.clone()),
                            Piece::Ref { app, setting } => {
                                nodo_api::TemplatePart::Reference { target: app.clone(), setting: setting.clone() }
                            }
                        })
                        .collect(),
                )),
            },
            Self::Bool(value) => Some(SettingInput::Literal(SettingLiteral::Bool(*value))),
            Self::NewSecret(secret) => Some(SettingInput::Secret(nodo_api::Secret::new(secret.expose()))),
            Self::SecretUnset | Self::SecretSet => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    pub key: String,
    pub label: String,
    pub help: String,
    pub requirement: String,
    /// Whether the package needs a value. An optional field left empty has none, rather than "".
    pub required: bool,
    pub kind: FieldKind,
    pub value: FieldValue,
}

impl Field {
    /// What saving `value` in this field sends. An emptied optional field goes back to having no
    /// value: sent as "", an int would fail to parse and a validator would see an empty string.
    pub fn input_for(&self, value: &FieldValue) -> Option<SettingInput> {
        match value {
            FieldValue::Text(text) if text.is_empty() && !self.required => Some(SettingInput::Reset),
            _ => value.to_input(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingsForm {
    pub package: String,
    pub fields: Vec<Field>,
    pub public_settings: Vec<String>,
}

/// One setting of another app that a field could reference.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReferenceOption {
    pub app: String,
    /// The name the reference uses.
    pub setting: String,
    pub label: String,
    pub help: String,
    pub kind: FieldKind,
    /// The current value of a public setting. Never set for a secret or a non-public setting.
    pub value: Option<String>,
    /// `Some` for a secret or a non-public setting: it needs the user's approval.
    pub locked: Option<Locked>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Locked {
    pub secret: bool,
    pub granted: bool,
}

impl ReferenceOption {
    pub fn path(&self) -> String {
        format!("{}.{}", self.app, self.setting)
    }
}

/// Everything a package's fields could reference, from the helper's `ListReferences`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReferenceList {
    pub options: Vec<ReferenceOption>,
}

/// What a field's value resolves to and implies, from the helper's `PreviewSetting`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FieldPreview {
    /// The value it was computed for; a preview of an older draft is not shown.
    pub for_value: Option<FieldValue>,
    pub resolved: Option<String>,
    pub problem: Option<String>,
    /// One per reference, in order: `Ok(value)` (value `None` for a secret) or why it is broken.
    pub chips: Vec<Result<Option<String>, String>>,
    pub new_dependencies: Vec<String>,
    /// (app, what), such as ("cuprated", "port 18081/tcp").
    pub new_access: Vec<(String, String)>,
}

impl FieldPreview {
    pub fn broken(&self) -> usize {
        self.chips.iter().filter(|chip| chip.is_err()).count()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RollbackExplanation {
    pub steps: Vec<(bool, String)>,
    /// What went wrong, in the app's or the helper's own words; the screens quote it.
    pub headline: String,
    /// What the owner can do about it.
    pub hint: String,
    pub blamed_field: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateNote {
    Ready,
    RestartNeeded,
    NewPermission(String),
    Skipped,
    /// Always waits for the user, for the reason given: a changed key or failed checks.
    Blocked(String),
    /// The publisher withdrew the system snapshot this device is on, named here. Updating
    /// moves this project's packages back to the offered snapshot's versions.
    Withdrawal(String),
}

/// The row and auto-update entry for the system snapshot, next to the packages.
pub const SYSTEM_BASE: &str = "system base";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateItem {
    pub name: String,
    pub from: String,
    pub to: String,
    pub source: String,
    pub third_party: bool,
    pub note: UpdateNote,
    pub held: bool,
    pub preselected: bool,
    /// The new version needs a larger encrypted volume, as words such as "256 MB to 512 MB".
    /// Growing it needs the device passphrase, which the screen asks for before applying.
    pub grows: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateResult {
    pub name: String,
    pub applied: bool,
    pub version: String,
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateFailure {
    pub name: String,
    pub headline: String,
    pub kept_version: String,
    pub restored: String,
    pub running: bool,
    /// The app's own last log line, when it wrote one.
    pub log_line: String,
    /// Why the device rolled it back, in the device's words, for when the app's log is empty.
    pub reason: String,
    pub verdict: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use = "what an update did, including a rollback, must reach the owner"]
pub struct UpdateReport {
    pub results: Vec<UpdateResult>,
    pub failure: Option<UpdateFailure>,
}

/// How Check now went. The apps' sources and the system snapshot are checked separately, and on
/// a device that cannot reach the snapshot server the system check fails every time, so one
/// failing must not hide what the other found. A source that could not be read is not a failure
/// here: the helper records it on the source, and `summary` reads it from there.
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use = "how a check went, including a failed system check, must reach the owner"]
pub struct CheckReport {
    pub apps: Result<(), String>,
    pub system: Result<(), String>,
}

/// What Check now tells the owner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckSummary {
    pub text: String,
    /// Something could not be checked, so the owner should not read the result as complete.
    pub trouble: bool,
    pub found: u64,
}

impl CheckReport {
    /// The result in words, from the updates and sources as they are after the check: what was
    /// found, then each source that could not be read by name, then the system check if it failed.
    pub fn summary(&self, updates: usize, feeds: &[Feed]) -> CheckSummary {
        // Problems come from other programs and may end with a full stop already.
        let clause = |text: &str| text.trim_end().trim_end_matches('.').to_owned();
        let unread: Vec<&Feed> = feeds.iter().filter(|feed| matches!(feed.status, FeedStatus::Unreachable(_))).collect();
        let unreadable: Vec<String> = unread
            .iter()
            .filter_map(|feed| match &feed.status {
                FeedStatus::Unreachable(problem) => Some(format!("Could not read {}: {}.", feed.shown(), clause(problem))),
                _ => None,
            })
            .collect();
        // Only a source that installed apps come from can hold an update for them. One that
        // nothing came from is still named, but does not stop the apps being up to date.
        let apps_unknown = unread.iter().any(|feed| !feed.installed_from.is_empty());
        let found = updates as u64;
        let mut parts = Vec::new();
        match &self.apps {
            Err(error) => parts.push(format!("Could not check for updates: {}.", clause(error))),
            Ok(()) => {
                parts.push(match (found, apps_unknown, self.system.is_ok()) {
                    (0, false, true) => "Up to date.".to_owned(),
                    (0, false, false) => "Apps up to date.".to_owned(),
                    // Whatever the unread sources hold is unknown, so nothing is called up to date.
                    (0, true, _) => "No updates in the sources that could be read.".to_owned(),
                    (n, _, _) => format!("{} available.", counted(n, "update")),
                });
                parts.extend(unreadable.iter().cloned());
            }
        }
        if let Err(error) = &self.system {
            if self.apps.as_ref().err() != Some(error) {
                parts.push(format!("The system check failed: {}.", clause(error)));
            }
        }
        let trouble = self.apps.is_err() || self.system.is_err() || !unreadable.is_empty();
        CheckSummary { text: parts.join(" "), trouble, found }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutoUpdateEntry {
    pub name: String,
    pub source: String,
    pub third_party: bool,
    pub enabled: bool,
    pub note: String,
}

impl AutoUpdateEntry {
    /// The only constructor, so a package is never opted in to auto-update by omission.
    pub fn new(name: &str, source: &str, third_party: bool, note: &str) -> Self {
        Self {
            name: name.to_owned(),
            source: source.to_owned(),
            third_party,
            enabled: false,
            note: note.to_owned(),
        }
    }

    /// Unattended updates from a feed nobody vetted run unreviewed code, so say so whenever the
    /// user is looking at the choice or has already made it.
    pub fn shows_warning(&self, focused: bool) -> bool {
        self.third_party && (focused || self.enabled)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AutoUpdatePrefs {
    pub frequency: String,
    pub frequencies: Vec<String>,
    /// Device-local `HH:MM` times.
    pub window_start: String,
    pub window_end: String,
    pub next_run: String,
    pub packages: Vec<AutoUpdateEntry>,
}

impl AutoUpdatePrefs {
    pub fn enabled_count(&self) -> usize {
        self.packages.iter().filter(|entry| entry.enabled).count()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogKind {
    Info,
    Error,
    Marker,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogLine {
    pub kind: LogKind,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LogView {
    pub lines: Vec<LogLine>,
    pub suggestion: Vec<String>,
    /// What the last line of `suggestion` points at, when it says what to do.
    pub suggestion_hint: Option<Hint>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckState {
    Passed,
    Failed,
    /// Could not be determined, such as a port nobody outside tested. Never shown as a pass.
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    pub state: CheckState,
    pub text: String,
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriveFailure {
    pub message: String,
    pub checks: Vec<Check>,
    pub waiting: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DriveAction {
    Retry,
    ReadOnlyCheck,
    Repair,
    Diagnostics,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NodeInfo {
    pub role: String,
    pub provider: String,
    pub state: String,
    pub height: String,
    pub peers: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnlockTarget {
    pub name: String,
    pub encrypted: bool,
    pub note: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttentionLevel {
    Info,
    Warning,
    Critical,
}

/// A line for Home's "Needs attention", from the health monitor or a failed update.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attention {
    pub level: AttentionLevel,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Overview {
    pub node: NodeInfo,
    pub device: Vec<(String, String)>,
    /// Service id to its role or origin, such as `monero-daemon` or `community`.
    pub service_origins: Vec<(String, String)>,
    pub drive: Option<DriveFailure>,
    pub restarted: String,
    pub unlock_targets: Vec<UnlockTarget>,
    pub updates_checked: String,
    /// First boot: no device passphrase exists yet, so setup comes before anything else.
    pub setup_needed: bool,
    /// The helper does not hold the device key, as after a restart. Sealed secrets, such as a
    /// domain provider's keys, can't be stored until the owner unlocks, even when no installed
    /// app has encrypted storage waiting.
    pub locked: bool,
    pub attention: Vec<Attention>,
    /// How busy the processor is and how warm it runs. `None` when the helper could not say,
    /// as one older than this question cannot.
    pub cpu: Option<nodo_api::CpuStatus>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Site {
    pub package: String,
    pub exposure: Exposure,
    pub local_url: String,
    pub onion_url: String,
    /// Host name, without a scheme, because this is the text the user types to go public.
    pub public_host: Option<String>,
    /// The other names the site answers at while public, each served or redirected to the host.
    pub public_aliases: Vec<nodo_api::PublicAlias>,
    pub locked: bool,
    /// Rate limiting is always on for public sites, except where the proxy reports it cannot
    /// enforce it for this site.
    pub rate_limit_unenforced: bool,
    /// Local exposure is on, but the device has no local address to serve it on.
    pub local_waiting: bool,
}

/// One domain whose dynamic DNS updates keep failing, worded for the screens.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DnsProblemView {
    pub domain: String,
    /// The provider's answers, one per refused record, as `shop: ...`.
    pub errors: Vec<String>,
    /// How long it has failed and when it tries again, as "Failing for 2 hours (38 tries). Next try in 12 minutes."
    pub detail: String,
}

impl DnsProblemView {
    /// Home's "Needs attention" line.
    pub fn attention(&self) -> Attention {
        let first = self.errors.first().map_or("", String::as_str);
        let more = match self.errors.len() {
            0 | 1 => String::new(),
            n => format!(" (and {} more)", n - 1),
        };
        Attention {
            level: AttentionLevel::Warning,
            text: format!("The DNS records of {} are not updating. {first}{more}. See Web.", self.domain),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WebOverview {
    pub sites: Vec<Site>,
    pub domain: String,
    pub provider: String,
    pub certificates: String,
    pub public_ip: String,
    pub dns_matches: bool,
    pub dns_changed: String,
    pub reachable: bool,
    /// Why local sites are not being served, and what to do about it.
    pub local_problem: Option<String>,
    pub local_remedy: Option<String>,
    /// Why the DNS records of local names under the domain lag behind the local address.
    pub local_records_note: Option<String>,
    /// `http://nodo.local`, where LAN devices get the local CA root, while it is served.
    pub trust_url: Option<String>,
    /// Domains whose records the dynamic DNS service is failing to update.
    pub dns_problems: Vec<DnsProblemView>,
    /// One row per served host, public and local.
    pub certs: Vec<CertRow>,
    pub acme: AcmeView,
}

impl WebOverview {
    pub fn cert(&self, host: &str) -> Option<&CertRow> {
        self.certs.iter().find(|c| c.host == host)
    }

    /// The certificate rows of one site, as the screens key sites.
    pub fn site_certs<'a>(&'a self, site: &'a str) -> impl Iterator<Item = &'a CertRow> + 'a {
        self.certs.iter().filter(move |c| c.site == site)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CertKind {
    Public,
    /// A local site named under the owner's domain.
    LocalDomain,
    /// A `.local` name with the device's own CA.
    LocalInternal,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CertRow {
    pub site: String,
    pub host: String,
    pub kind: CertKind,
    pub state: nodo_api::CertState,
    pub issuer: String,
    pub days_left: Option<u64>,
    /// Such as "3 days ago".
    pub renewed: Option<String>,
    /// `HTTP-01`, `TLS-ALPN-01` or `DNS-01`.
    pub challenge: Option<String>,
    pub problem: Option<String>,
    pub problem_detail: Option<String>,
}

/// The certificate choices and what the helper picked.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AcmeView {
    pub email: String,
    pub staging: bool,
    /// Set when a test ACME server replaces Let's Encrypt, to its address.
    pub test_server: Option<String>,
    /// DNS-01 through the provider, so no port is needed.
    pub dns01: bool,
    /// The method in words, or why ports are needed.
    pub challenge: String,
    /// Extra fields the provider's certificate module needs, such as GoDaddy's key and secret.
    pub dns01_fields: Vec<String>,
    pub dns01_stored: bool,
    pub local_domain: Option<String>,
    pub local_address: Option<String>,
    /// SHA-256 of the local CA root, for checking it when trusting it on a computer.
    pub local_ca: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Capability {
    Yes,
    Account,
    Limited,
    PortsNeeded,
    NoApi,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Provider {
    pub name: String,
    pub dynamic_dns: Capability,
    pub https_without_ports: Capability,
    pub instructions: String,
    /// The provider's credential fields, in the order the helper wants them.
    pub fields: Vec<String>,
    /// A note on certificates without open ports, such as different credentials.
    pub dns01_note: Option<String>,
    /// The provider's API lists the domains a key controls, so the owner never types the domain.
    pub lists_domains: bool,
}

/// A provider account the owner connected, with the domains its key controls.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ConnectedProvider {
    /// The helper's id, such as `cloudflare` or `cloudflare-2`.
    pub id: String,
    pub name: String,
    pub domains: Vec<ConnectedDomain>,
    pub lists_domains: bool,
    /// Why the last look at its domains failed, or a domain a site uses that it no longer lists.
    pub problem: Option<String>,
    /// Which key the connection holds: the credential's field and a masked hint, such as
    /// `("api_key", "pk1_3f9a…c2d1")`. `None` until the helper has read it.
    pub key: Option<(String, String)>,
    /// When its domains were last looked up, such as "5 minutes ago".
    pub checked: Option<String>,
    /// Domains in the provider account the key may not change yet: the name, and what to switch on.
    pub blocked: Vec<(String, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ConnectedDomain {
    pub name: String,
    /// The apps whose internet address is under this domain.
    pub used_by: Vec<String>,
    /// Another connected provider that holds this domain and is used for it instead.
    pub held_by: Option<String>,
}

impl Provider {
    /// Providers without an API are unsupported outright. There is no guided DNS move for them.
    pub fn is_supported(&self) -> bool {
        self.dynamic_dns != Capability::NoApi
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RouterHelp {
    pub admin_page: String,
    pub forward_http: String,
    pub forward_https: String,
    pub device_ip: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublicPlan {
    pub url: String,
    pub host: String,
    pub dns_record: String,
    pub firewall: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use = "a check is only worth running if its result is shown"]
pub enum Reachability {
    /// `manual` explains how to test the ports from outside, when nothing outside tested them.
    Checked { checks: Vec<Check>, router: Option<RouterHelp>, plan: Option<PublicPlan>, manual: Vec<String> },
    Cgnat { wan_address: String, wan_range: String, internet_address: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PublicAccess {
    pub require_password: bool,
}

/// Read-only text shown in an overlay.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Document {
    pub title: String,
    pub lines: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DocKind {
    Changelog(String),
    AutoUpdateHistory,
    Versions(String),
    FileList(String),
    InstallLog(String),
    FeedPackages(String),
    ProviderKeys(String),
    RouterGuides,
    PublicIpFromIsp,
    Ipv6,
    RelayTunnel,
}

/// What a backend can do beyond asking and answering. The screens read this instead of assuming,
/// so a test backend that can do more than the device cannot make a screen offer what the device
/// lacks. The default is the least, which is what the helper does today; `MockBackend` starts from
/// `HelperBackend::CAPABILITIES` and a test asserts the two stay equal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Capabilities {
    /// `start_install` answers while the install is still running, and `poll_install` then
    /// reports its steps. Without it `start_install` answers once the install is over.
    pub install_progress: bool,
    /// `cancel_install` can stop an install part way.
    pub cancel_install: bool,
    /// `copy_report` puts a report somewhere the owner can fetch it.
    pub copy_report: bool,
    /// `set_public_access` can put a password in front of a site.
    pub site_password: bool,
}

/// The state every top-level screen reads from.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Snapshot {
    /// What the backend can do, read with the rest so the screens never assume it.
    pub capabilities: Capabilities,
    pub services: Vec<nodo_api::ServiceStatus>,
    pub overview: Overview,
    pub catalog: Vec<PackageSummary>,
    pub feeds: Vec<Feed>,
    pub updates: Vec<UpdateItem>,
    pub web: WebOverview,
    pub providers: Vec<Provider>,
    /// Why the provider catalog could not be read, so the add flow says so instead of offering
    /// an empty list.
    pub providers_error: Option<String>,
    /// The provider accounts the owner connected.
    pub connected: Vec<ConnectedProvider>,
    pub log_sources: Vec<String>,
    pub auto_update: AutoUpdatePrefs,
    /// Areas whose backing system does not exist yet, with the reason. Their screens say so
    /// instead of showing sample data.
    pub unavailable: Vec<(Area, String)>,
    /// One line about system snapshot updates for the Updates screen, when there is anything
    /// to say: the installed snapshot, the last check, or why it failed.
    pub system_note: Option<String>,
    /// Installed apps with a setup page for the owner, and its title, such as ("pingers", "Setup").
    pub owner_pages: Vec<(String, String)>,
    /// The web GUI: whether the owner turned it on and where it answers. `None` when the helper
    /// did not say.
    pub web_gui: Option<nodo_api::WebGuiStatus>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Area {
    Catalog,
    Feeds,
    Updates,
    AutoUpdate,
    Providers,
    Reachability,
}

impl Snapshot {
    /// What source `name` is shown as: the name the owner gave it, or `name` itself.
    pub fn feed_shown<'a>(&'a self, name: &'a str) -> &'a str {
        self.feeds.iter().find(|feed| feed.name == name).map_or(name, Feed::shown)
    }

    pub fn unavailable(&self, area: Area) -> Option<&str> {
        self.unavailable.iter().find(|(a, _)| *a == area).map(|(_, reason)| reason.as_str())
    }
}

/// Screen data outside `nodo_api`. Errors are text because they are only ever shown.
pub trait ScreenData {
    /// No default, so every backend has to say what it can do.
    fn capabilities(&self) -> Capabilities;
    fn overview(&self) -> Overview;
    fn catalog(&self) -> Vec<PackageSummary>;
    fn package_detail(&self, id: &PackageId) -> Option<PackageDetail>;
    fn install_gate(&self, id: &PackageId) -> InstallGate;
    fn start_install(
        &mut self,
        id: &PackageId,
        approval: Option<&nodo_api::PermissionApproval>,
        passphrase: Option<&Secret>,
        data_drive: Option<bool>,
    ) -> Result<InstallSnapshot, String>;
    /// `None` unless [`Capabilities::install_progress`].
    fn poll_install(&mut self) -> Option<InstallSnapshot>;
    /// `None` unless [`Capabilities::cancel_install`].
    fn cancel_install(&mut self) -> Option<InstallSnapshot>;

    fn feeds(&self) -> Vec<Feed>;
    fn probe_feed(&self, address: &str) -> Result<FeedProbe, String>;
    fn trust_feed(&mut self, probe: &FeedProbe) -> Result<(), String>;
    // These say why they failed, so the owner learns a click did not work.
    fn refresh_feeds(&mut self) -> Result<(), String>;
    fn toggle_feed(&mut self, name: &str) -> Result<(), String>;
    fn remove_feed(&mut self, name: &str) -> Result<(), String>;
    /// Gives feed `name` a name to show; `None` goes back to the one the device made.
    fn rename_feed(&mut self, name: &str, label: Option<&str>) -> Result<(), String>;
    fn key_change(&self, feed: &str) -> Option<KeyChange>;
    /// `typed` is the feed name as the user typed it. The helper checks it, and both keys.
    fn trust_new_key(&mut self, change: &KeyChange, typed: &str) -> Result<(), String>;

    fn settings_form(&self, package: &str) -> Option<SettingsForm>;
    fn explain_rollback(&self, package: &str, reason: &str) -> RollbackExplanation;
    /// The helper's name for a site the screens know by one string. Sites are keyed by package
    /// in the mock, where every package serves one site.
    fn site_id(&self, key: &str) -> SiteId {
        SiteId { package: key.to_owned(), site: key.to_owned() }
    }

    fn updates(&self) -> Vec<UpdateItem>;
    /// Asks the feeds for new versions, and the system for a new snapshot. What it found arrives
    /// with the next snapshot, and sources that could not be read are marked on them.
    fn check_updates(&mut self) -> CheckReport;
    fn update_review(&self, name: &str) -> Option<ReviewData>;
    /// `approvals` are the reviews the user confirmed, for updates that ask for more.
    fn apply_updates(&mut self, names: &[String], approvals: &[(String, nodo_api::PermissionApproval)]) -> UpdateReport;
    /// The same, with the device passphrase, for updates that grow encrypted storage.
    fn apply_updates_with_passphrase(
        &mut self,
        names: &[String],
        approvals: &[(String, nodo_api::PermissionApproval)],
        _passphrase: &Secret,
    ) -> UpdateReport {
        self.apply_updates(names, approvals)
    }
    /// The line about system snapshot updates, read with the updates.
    fn system_note(&self) -> Option<String> {
        None
    }
    /// Says why when the helper could not record the hold, so the list does not look held
    /// when it is not.
    fn set_held(&mut self, name: &str, held: bool) -> Result<(), String>;
    fn auto_update(&self) -> AutoUpdatePrefs;
    fn save_auto_update(&mut self, prefs: &AutoUpdatePrefs) -> Result<(), String>;
    /// Returns the text to show the user about where the report went.
    fn copy_report(&mut self, subject: &str) -> Result<String, String>;

    fn logs(&self, source: &str) -> LogView;
    fn log_sources(&self) -> Vec<String>;
    fn drive_action(&mut self, action: DriveAction) -> Result<Document, String>;

    fn web(&self) -> WebOverview;
    /// The companies a provider account can be added at, or why they could not be read.
    fn providers(&self) -> Result<Vec<Provider>, String>;
    /// The provider accounts connected, with their domains.
    fn connected_providers(&self) -> Vec<ConnectedProvider>;
    /// Connects one more provider account. The helper lists the domains the key controls, which also
    /// proves the key works; `domain` is only for a provider that cannot list them.
    fn add_provider(
        &mut self,
        provider: &str,
        domain: Option<&str>,
        api_key: &Secret,
        secret_key: &Secret,
    ) -> Result<ConnectedProvider, String>;
    /// Refused by the helper while an app's internet address is under one of its domains.
    fn remove_provider(&mut self, id: &str) -> Result<(), String>;
    /// Looks at the provider's domains again.
    fn refresh_provider(&mut self, id: &str) -> Result<ConnectedProvider, String>;
    fn reachability(&mut self, site: &str) -> Reachability;
    /// Saves the site's public host and the other names it answers at, all of them: a name left
    /// out is removed. While the site is public a new name goes on the internet at once, so
    /// `confirm_added` lists the new names the owner confirmed; without them it is refused.
    fn set_public_host(&mut self, site: &str, host: &str, aliases: &[nodo_api::PublicAlias], confirm_added: &[String]) -> Result<(), String>;
    fn set_public_access(&mut self, site: &str, access: &PublicAccess) -> Result<(), String>;
    fn save_acme(&mut self, _settings: &nodo_api::AcmeSettingsInput) -> Result<(), String> {
        Err("Certificate settings are not available here.".to_owned())
    }
    /// The provider's separate certificate credentials, as two fields such as key and secret.
    fn save_dns01(&mut self, _first: &Secret, _second: &Secret) -> Result<(), String> {
        Err("Certificate settings are not available here.".to_owned())
    }
    fn check_local_names(&mut self) -> Result<Vec<nodo_api::LocalNameCheck>, String> {
        Err("Checking local names is not available here.".to_owned())
    }

    fn document(&self, kind: &DocKind) -> Document;

    fn ssh_keys(&self) -> Result<Vec<nodo_api::SshKey>, String>;
    fn add_ssh_key(&mut self, line: &str) -> Result<(), String>;
    fn remove_ssh_key(&mut self, fingerprint: &str) -> Result<(), String>;
    /// See [`Snapshot::unavailable`]. Read after the other snapshot calls.
    fn unavailable(&self) -> Vec<(Area, String)> {
        Vec::new()
    }

    /// Each different `ApiError::Locked` the helper answered since this was last asked, in the
    /// order they first came, and forgets them. Results reach an interface as text, so this is
    /// how one that can do something about a refusal for want of an unlock (the built-in screen
    /// asks for its PIN and runs the change again) learns that there was one. One call can meet
    /// several: a change the screen's lock refuses, and then a read the locked device refuses.
    /// Empty from a backend that keeps no such record.
    fn take_refusals(&mut self) -> Vec<nodo_api::ApiError> {
        Vec::new()
    }

    fn backups(&self) -> Result<Vec<nodo_api::BackupInfo>, String> {
        Err("Backups are not available here.".to_owned())
    }
    fn create_backup(
        &mut self,
        _device_passphrase: Option<&Secret>,
        _backup_passphrase: &Secret,
    ) -> Result<nodo_api::BackupCreated, String> {
        Err("Backups are not available here.".to_owned())
    }
    fn inspect_backup(&mut self, _name: &str, _passphrase: &Secret) -> Result<nodo_api::BackupContents, String> {
        Err("Backups are not available here.".to_owned())
    }
    fn restore_backup(
        &mut self,
        _name: &str,
        _passphrase: &Secret,
        _new_device_passphrase: Option<&Secret>,
        _typed: &str,
    ) -> Result<nodo_api::RestoreReport, String> {
        Err("Backups are not available here.".to_owned())
    }

    fn usb_drives(&self) -> Result<Vec<nodo_api::UsbDrive>, String> {
        Err("USB drives are not available here.".to_owned())
    }
    fn usb_backups(&self, _device: &str) -> Result<nodo_api::UsbBackupList, String> {
        Err("USB drives are not available here.".to_owned())
    }
    fn create_usb_backup(
        &mut self,
        _device: &str,
        _device_passphrase: Option<&Secret>,
        _backup_passphrase: &Secret,
    ) -> Result<nodo_api::BackupCreated, String> {
        Err("USB drives are not available here.".to_owned())
    }
    fn inspect_usb_backup(
        &mut self,
        _device: &str,
        _name: &str,
        _passphrase: &Secret,
    ) -> Result<nodo_api::BackupContents, String> {
        Err("USB drives are not available here.".to_owned())
    }
    fn restore_usb_backup(
        &mut self,
        _device: &str,
        _name: &str,
        _passphrase: &Secret,
        _new_device_passphrase: Option<&Secret>,
        _typed: &str,
    ) -> Result<nodo_api::RestoreReport, String> {
        Err("USB drives are not available here.".to_owned())
    }

    /// Installed apps with a setup page for the owner, and its title. Read with the snapshot.
    fn owner_pages(&self) -> Vec<(String, String)> {
        Vec::new()
    }
    /// Installs a reviewed bundle, approving exactly what the review showed: every package to
    /// install, the declared grants, the owner's answers and data drive choices.
    fn install_bundle(
        &mut self,
        _review: &nodo_api::BundleReview,
        _answers: Vec<nodo_api::BundleAnswer>,
        _data_drive: Vec<String>,
        _passphrase: Option<&Secret>,
    ) -> Result<nodo_api::BundleReport, String> {
        Err("Installing several apps at once is not available here.".to_owned())
    }
    /// An app's setup page. The device passphrase is checked like an unlock.
    fn owner_page(&mut self, _package: &str, _passphrase: &Secret) -> Result<nodo_api::OwnerPageView, nodo_api::ApiError> {
        Err(nodo_api::ApiError::NotImplemented("setup pages".to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed(name: &str, status: FeedStatus) -> Feed {
        Feed {
            installed_from: vec![format!("{name}-app")],
            name: name.to_owned(),
            label: None,
            packages: 1,
            key_state: KeyState::Pinned,
            checked: String::new(),
            status,
            address: name.to_owned(),
            fingerprint: String::new(),
            added: String::new(),
        }
    }

    /// A helper that cannot be reached fails both checks with the same words; they are said once.
    #[test]
    fn a_check_summary_says_each_failure_once() {
        let down = "cannot reach the helper".to_owned();
        let report = CheckReport { apps: Err(down.clone()), system: Err(down) };
        let summary = report.summary(0, &[feed("tui-feed", FeedStatus::Unreachable("gone".to_owned()))]);
        assert_eq!(summary.text, "Could not check for updates: cannot reach the helper.");
        assert!(summary.trouble);
    }

    /// Every unreadable source is named; a disabled or blocked one is not a reading problem.
    #[test]
    fn a_check_summary_names_every_source_it_could_not_read() {
        let report = CheckReport { apps: Ok(()), system: Ok(()) };
        let feeds = [
            feed("one", FeedStatus::Unreachable("no answer.".to_owned())),
            feed("two", FeedStatus::Unreachable("bad signature".to_owned())),
            feed("three", FeedStatus::Disabled),
            feed("four", FeedStatus::Blocked),
            feed("five", FeedStatus::Healthy),
        ];
        let summary = report.summary(2, &feeds);
        assert_eq!(summary.text, "2 updates available. Could not read one: no answer. Could not read two: bad signature.");
        assert_eq!((summary.trouble, summary.found), (true, 2));
        let clean = report.summary(0, &feeds[2..]);
        assert_eq!((clean.text.as_str(), clean.trouble), ("Up to date.", false));
        let unknown = report.summary(0, &feeds);
        assert!(unknown.text.starts_with("No updates in the sources that could be read."), "{}", unknown.text);
    }

    /// A source nothing was installed from is named, but cannot hold an update for the apps.
    #[test]
    fn an_unread_source_nothing_came_from_leaves_the_apps_up_to_date() {
        let report = CheckReport { apps: Ok(()), system: Ok(()) };
        let mut unused = feed("monokulo", FeedStatus::Unreachable("no answer".to_owned()));
        unused.installed_from.clear();
        let summary = report.summary(0, &[unused, feed("tui-feed", FeedStatus::Healthy)]);
        assert_eq!(summary.text, "Up to date. Could not read monokulo: no answer.");
        assert!(summary.trouble);
    }
}
