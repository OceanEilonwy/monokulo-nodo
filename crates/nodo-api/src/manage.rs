//! Types for feeds, package installs, updates, health and backups.
//!
//! Kept apart from the core types in `lib.rs` so that each area can grow without touching the
//! others. Every confirmation here is checked by the helper, never only by a client.

use serde::{Deserialize, Serialize};

/// What a feed's address answered, before anything is trusted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeedProbe {
    /// The name the feed will have on this device.
    pub name: String,
    pub address: String,
    /// The signing key the user compares with what the publisher announces.
    pub fingerprint: String,
    pub packages: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledFromFeed {
    pub package: String,
    pub version: String,
}

/// A feed now signed by a key other than the pinned one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeedKeyChange {
    pub feed: String,
    pub address: String,
    pub pinned: String,
    pub offered: String,
    pub affected: Vec<InstalledFromFeed>,
}

/// Trusting a new key names both keys, so it cannot be replayed for a later change, and carries
/// the feed name exactly as the user typed it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyChangeConfirmation {
    pub from: String,
    pub to: String,
    pub typed_feed_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogEntry {
    pub feed: String,
    pub name: String,
    /// `version_revision`, as the feed's index lists it.
    pub version: String,
    /// The installed `version_revision`, when installed from this feed.
    pub installed: Option<String>,
    pub size_bytes: u64,
    /// How many other apps installing this one sets up (`[bundle]`), when the helper knows: the
    /// feed's index carries no manifest, so it is known once this version was reviewed or
    /// installed.
    pub bundle: Option<u32>,
}

/// The user's approval of exactly what a package version asks for: its `pkgver` and the lines
/// of its permission summary as they were shown. The helper installs only if the package still
/// asks for precisely these.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionApproval {
    pub pkgver: String,
    pub permissions: Vec<String>,
}

/// A package downloaded, verified and inspected, waiting for the user. Nothing is installed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstallReview {
    pub feed: String,
    pub package: String,
    pub pkgver: String,
    /// Everything this version asks for, one line each. Quote these in a [`PermissionApproval`].
    pub permissions: Vec<String>,
    /// What goes beyond the previous approval. Everything, on a first install.
    pub added: Vec<String>,
    pub first_install: bool,
    pub encrypted_storage: bool,
    /// Its encrypted volume does not exist yet, so installing needs the device passphrase.
    pub needs_passphrase: bool,
    /// The package heads a bundle of this many other apps: install it with
    /// [`crate::Request::ReviewBundle`] and [`crate::Request::InstallBundle`], which set them up too.
    pub bundle: Option<u32>,
    /// Whether the device's data drive is connected and mounted.
    #[serde(default)]
    pub data_drive_present: bool,
}

/// One package of a bundle as its review found it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BundleMember {
    pub review: InstallReview,
    /// The `version_revision` already installed from this feed. Such a package is skipped: its
    /// settings are kept and no answers are applied to it, and it needs no approval.
    pub installed: Option<String>,
}

/// A grant the bundle records, with the line the review shows for it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BundleGrant {
    pub grant: crate::SettingGrant,
    /// Such as "pingers-server may read the setting server_credential of pingers-push-relay".
    pub text: String,
}

/// A setting the owner fills in before anything installs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BundleAsk {
    pub package: String,
    pub setting: String,
    pub label: String,
    pub help: String,
    /// A masked field; the value is a secret end to end and never shown again.
    pub secret: bool,
    /// The package is installed already, so this answer would not be applied and is not asked.
    pub skipped: bool,
}

/// Everything a bundle installs, reviewed together. Nothing is installed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BundleReview {
    pub feed: String,
    /// The head, which declares the bundle.
    pub package: String,
    /// In install order, the head last, one per package.
    pub members: Vec<BundleMember>,
    /// Quote these, in order, in [`crate::Request::InstallBundle`].
    pub grants: Vec<BundleGrant>,
    pub asks: Vec<BundleAsk>,
    /// Members whose data may go on the data drive; offered on by default when one is present.
    pub data_drive: Vec<String>,
    pub data_drive_present: bool,
    /// A package to install keeps new encrypted storage, or a secret answer needs the device key
    /// while the device is locked.
    pub needs_passphrase: bool,
}

/// The owner's answer to one ask. Every answer travels as a secret, so `Debug` never prints it;
/// the helper applies a non-secret one as text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BundleAnswer {
    pub package: String,
    pub setting: String,
    pub value: crate::Secret,
}

/// What a bundle install did, package by package, in install order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BundleReport {
    pub package: String,
    pub members: Vec<BundleMemberReport>,
    /// Which package stopped the install and why. Packages installed before it stay installed,
    /// and installing the bundle again skips them.
    pub problem: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BundleMemberReport {
    pub package: String,
    /// `Done` installed, `Skipped` already installed, `Failed` stopped the install, `Pending`
    /// not reached.
    pub state: StepState,
    pub note: String,
    /// The package's own install steps, when it was installed or failed installing.
    pub report: Option<InstallReport>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum StepState {
    Done,
    Failed,
    Skipped,
    Pending,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstallStep {
    pub name: String,
    pub note: String,
    pub state: StepState,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstallReport {
    pub pkgver: String,
    pub steps: Vec<InstallStep>,
    pub details: Vec<String>,
    /// Set when the install failed, saying why and what was undone.
    pub problem: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum UpdateEventKind {
    Updated,
    RolledBack { reason: String },
    /// The new version failed and the old one did not come back.
    RollbackFailed { reason: String, rollback_error: String },
    Postponed { wait: String },
    /// Refused before anything changed: the old version kept running, nothing was put back and
    /// the version is not held. The reason is the device's, not the app's.
    NotUpdated { reason: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateEvent {
    pub at: u64,
    pub package: String,
    pub from: String,
    pub to: String,
    pub kind: UpdateEventKind,
}

/// An available update and what the feed gate found out about it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateCandidate {
    pub info: crate::UpdateInfo,
    /// Permissions beyond the approved ones, one line each.
    pub added: Vec<String>,
    pub key_changed: bool,
    /// Why the update failed the install checks, if it did.
    pub checks_failed: Option<String>,
    pub automatic: bool,
    /// What an automatic run would do with it, in words.
    pub verdict: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateStatus {
    pub candidates: Vec<UpdateCandidate>,
    pub last_check: Option<u64>,
    /// Failed updates, and updates an unattended run refused, kept for Home until dismissed.
    pub attention: Vec<UpdateEvent>,
    pub history: Vec<UpdateEvent>,
    /// When the automatic install window next opens, as device-local `HH:MM`, if any package is
    /// automatic.
    pub next_window: Option<String>,
}

/// One update the user selected. `approval` is needed when it asks for new permissions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateApproval {
    pub package: String,
    pub to: String,
    pub approval: Option<PermissionApproval>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum UpdateOutcome {
    Updated,
    RolledBack {
        reason: String,
        recovered: bool,
        rollback_error: Option<String>,
    },
    /// Nothing was changed, for the reason given, and nothing is held. Also what an update the
    /// helper started preparing but refused before changing anything reports.
    Refused(String),
    Postponed(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateResult {
    pub package: String,
    pub from: String,
    pub to: String,
    pub outcome: UpdateOutcome,
    /// The last log lines of a failed health check.
    pub log: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum HealthSeverity {
    Info,
    Warning,
    Critical,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HealthNote {
    pub severity: HealthSeverity,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiskHealth {
    pub name: String,
    pub path: String,
    pub mounted: bool,
    pub total_bytes: u64,
    pub free_bytes: u64,
    /// `Ok`, `Low` or `Critical`.
    pub level: String,
}

/// The health daemon's report and the boot notice, for Home.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HealthSummary {
    /// Whether the health daemon's report exists and is fresh. Without it nothing below is known.
    pub reporting: bool,
    pub generated_at: u64,
    /// Most severe first.
    pub notes: Vec<HealthNote>,
    pub disks: Vec<DiskHealth>,
    /// Services stopped to protect a disk. They start again by themselves.
    pub stopped: Vec<String>,
    pub refuse_installs: bool,
    pub time_synced: bool,
    /// Tenths of a degree, so the type stays comparable.
    pub temperature_decic: Option<i32>,
    /// The SSD's own sensor, in tenths of a degree. Absent from older helpers.
    #[serde(default)]
    pub ssd_temperature_decic: Option<i32>,
    /// Set when the device fell back to its previous system after a failed one.
    pub boot_fallback: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupInfo {
    /// A plain file name in the helper's backup directory.
    pub name: String,
    pub size_bytes: u64,
    pub created: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupCreated {
    pub info: BackupInfo,
    pub entries: u32,
    pub has_device_key: bool,
    /// Sources that did not exist, such as a package that keeps no settings.
    pub missing: Vec<String>,
    /// Encrypted storage that was locked and so is not in the backup.
    pub locked: Vec<String>,
}

/// A verified backup's contents. Reading it needs the backup passphrase.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupContents {
    pub name: String,
    pub entries: u32,
    pub has_device_key: bool,
    /// Packages whose settings it holds.
    pub settings: Vec<String>,
    /// Packages whose encrypted storage it holds.
    pub storage: Vec<String>,
    pub onion_keys: bool,
    /// Services the restore stops while it writes, and starts again after.
    pub services_to_stop: Vec<String>,
}

/// The word the user types to confirm a restore, which overwrites settings, secrets and storage.
pub const RESTORE_WORD: &str = "restore";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestoreReport {
    pub restored: Vec<String>,
    pub skipped: Vec<String>,
    pub stopped: Vec<String>,
    pub restarted: Vec<String>,
}

/// A removable drive for backups. Only drives the kernel reports as removable or attached over
/// USB are listed, and never the system disk or the data drive.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsbDrive {
    /// The kernel's name for the partition, or for the disk when it has no partitions, such as
    /// `sdb1`. Requests quote it back, and the helper checks it again each time.
    pub device: String,
    pub label: Option<String>,
    /// Vendor and model, as the drive reports them.
    pub model: String,
    pub filesystem: Option<String>,
    pub size_bytes: u64,
    pub read_only: bool,
    /// Why backups cannot use it, such as an unsupported filesystem. `None` when they can.
    pub problem: Option<String>,
}

/// The backups in the `monokulo-nodo` folder of a removable drive.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsbBackupList {
    pub device: String,
    pub backups: Vec<BackupInfo>,
    pub free_bytes: u64,
    pub read_only: bool,
}
