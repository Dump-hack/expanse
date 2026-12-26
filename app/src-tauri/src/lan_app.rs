//! Glue between the authoritative group, the authenticated transport and local Tauri effects.

use super::{apply, engine, i18n, lan, platform, state, Core, Effect, Settings, Snapshot, Stats};
use crate::lan_state::{
    self, ActionRequest, ActionResult, Authority, DeviceStatus, History, Occurrence, Presence,
    PresenceClock, Protection, SharedConfig, TrayActionReceipt, TrayActionTarget, Update, STALE,
};
use crate::setting_assets::{self, Assembly, AssetKey, AssetRef, WireChunk};
use crate::setting_entries::{self, LocalSettingVersions, SettingEntries, CSS_SETTING_KEY};
use crate::settings::{Backup, BackupSound, BACKUP_VERSION};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{mpsc, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};
use uuid::Uuid;

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct SyncView {
    pub connection: String,
    pub incomplete: bool,
    pub devices: u8,
    #[serde(default)]
    pub total_devices: u8,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub members: Vec<lan::MemberStatus>,
}

#[derive(Serialize)]
pub struct StatsReport {
    #[serde(flatten)]
    stats: Stats,
    #[serde(skip_serializing_if = "Option::is_none")]
    report_day: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    source: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    work_mins: Option<u32>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct TrayActionContext {
    source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    session: Option<Uuid>,
    epoch: u64,
    cycle_id: u64,
    break_id: Option<u64>,
    #[serde(flatten)]
    target: TrayActionTarget,
}

impl TrayActionContext {
    fn matches_break(&self, other: &Self) -> bool {
        self.source == other.source && self.epoch == other.epoch && self.cycle_id == other.cycle_id
            && self.break_id == other.break_id && self.target == other.target
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct TrayView {
    ready: bool,
    can_act: bool,
    can_emergency_exit: bool,
    source: String,
    context: TrayActionContext,
}

#[derive(Serialize)]
pub struct EmergencyExitReceipt {
    peer_unconfirmed: bool,
}

#[derive(Serialize, Clone)]
pub struct PresentedReminder {
    #[serde(flatten)]
    pub reminder: super::Reminder,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub occurrence_id: Option<u64>,
}

pub struct LanApp {
    network: lan::Lan,
    runtime: Mutex<Runtime>,
    // Serialize opening and immediately dismissing the same set of native windows.
    presentation: Mutex<()>,
    dir: PathBuf,
}

// A cached snapshot can seed the offline scheduler. Only live session data can
// authorize actions or a return to the group.
#[derive(Serialize, Deserialize)]
struct ClientCheckpoint {
    group_id: String,
    latest: Option<Update>,
    snapshot_received_local_ms: i64,
    offline: Option<OfflineProgress>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    authority_cycle_id: Option<u64>,
}

impl ClientCheckpoint {
    fn into_host_offline(self, authority: &Authority) -> Option<OfflineProgress> {
        self.offline.filter(|_| self.group_id == authority.group_id
            && self.authority_cycle_id == Some(authority.cycle_id))
    }
}

#[derive(Serialize, Deserialize)]
struct OfflineProgress {
    #[serde(default)]
    mode: OfflineMode,
    snapshot: Snapshot,
    cadence: engine::OfflineCadence,
    saved_ms: i64,
    inherited_break: bool,
    #[serde(default, skip_serializing_if = "SettingEntries::is_empty")]
    settings: SettingEntries,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    assets: Vec<VersionedAsset>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct LocalConfig {
    versions: LocalSettingVersions,
    group: Option<GroupSettings>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct GroupSettings {
    id: String,
    entries: SettingEntries,
    assets: Vec<VersionedAsset>,
    pending: SettingEntries,
    pending_assets: Vec<AssetEdit>,
}

impl GroupSettings {
    fn set_asset(&mut self, edit: &AssetEdit, version: setting_entries::SettingVersion) {
        self.assets.retain(|entry| entry.asset.key != edit.key);
        if let Some(asset) = &edit.content {
            self.assets.push(VersionedAsset {
                asset: asset.clone(), revision: version.revision, modified_at_ms: version.modified_at_ms,
            });
        }
    }

    fn reconcile(&mut self, snapshot: &ConfigSnapshot) -> Result<(), String> {
        self.pending.retain_newer_than(&snapshot.entries);
        self.pending_assets.retain(|asset| self.pending.version(&asset.setting_key()).is_some());
        self.entries = snapshot.entries.clone();
        self.assets.clone_from(&snapshot.assets);
        self.entries.merge_versioned(&self.pending)?;
        for asset in self.pending_assets.clone() {
            if let Some(version) = self.entries.version(&asset.setting_key()) {
                self.set_asset(&asset, version);
            }
        }
        Ok(())
    }

    fn load_legacy_offline(
        &mut self, before: &Settings, offline: &Settings, assets: Vec<VersionedAsset>,
        saved_ms: i64, writer: &str,
    ) -> Result<(), String> {
        let mut changes = setting_entries::changes(before, offline);
        let keys: HashSet<_> = self.assets.iter().chain(&assets).map(|entry| entry.asset.key.clone()).collect();
        for key in keys {
            let old = self.assets.iter().find(|entry| entry.asset.key == key).map(|entry| &entry.asset);
            let new = assets.iter().find(|entry| entry.asset.key == key).map(|entry| &entry.asset);
            if old != new {
                let edit = AssetEdit { key, content: new.cloned() };
                changes.insert(edit.setting_key(), edit.setting_value(offline));
                self.pending_assets.push(edit);
            }
        }
        self.pending = self.entries.version_changes(changes, saved_ms, writer)?;
        self.entries.merge_versioned(&self.pending)?;
        self.assets = assets;
        Ok(())
    }
}

// Keep the effective values, their versions and unsent edits in one atomic local file.
// The flattened values remain readable by builds that predate settings synchronization.
#[derive(Serialize)]
struct SettingsFile<'a> {
    #[serde(flatten)]
    settings: &'a Settings,
    #[serde(rename = "_lan_sync")]
    config: &'a LocalConfig,
}

#[derive(Deserialize)]
struct SettingsFileMetadata {
    #[serde(default, rename = "_lan_sync")]
    config: LocalConfig,
}

#[derive(Default)]
struct ConfigSession {
    session: Option<Uuid>,
    received: bool,
    ready_revision: Option<u64>,
    sending: bool,
    retry_at: Option<Instant>,
}

struct PendingReply {
    session: Uuid,
    sender: mpsc::SyncSender<ActionResult>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
enum OfflineMode {
    // A legacy checkpoint has no reason field. Preserve a possible user choice.
    #[default]
    Manual,
    Disconnected,
}

#[derive(Clone, Copy)]
enum OfflineChange {
    Enter(OfflineMode),
    Return(OfflineMode),
}

#[derive(Clone, Copy)]
struct SnapshotReceipt {
    session: Uuid,
    at: Instant,
}

const MISSED_SNAPSHOT: Duration = Duration::from_secs(2);
const DEVICE_STATUS_INTERVAL: Duration = Duration::from_secs(2);
// A peer reports every two seconds, so allow one local ticker frame for delivery.
const MISSED_DEVICE_STATUS: Duration = Duration::from_secs(DEVICE_STATUS_INTERVAL.as_secs() + 1);

#[cfg(debug_assertions)]
#[derive(Default)]
struct ClientStateLog {
    gap_open: bool,
    inherited_overlay: Option<(u64, Instant)>,
    last_warning: HashMap<&'static str, Instant>,
}

#[cfg(debug_assertions)]
impl ClientStateLog {
    fn start_gap(&mut self) -> bool {
        !std::mem::replace(&mut self.gap_open, true)
    }

    fn fresh_snapshot(&mut self, first: bool, offline: Option<OfflineMode>, gap: Duration) -> Option<&'static str> {
        let recovering = std::mem::take(&mut self.gap_open) || (!first && offline.is_some() && gap >= STALE);
        match (first, offline, recovering) {
            (false, _, false) => None,
            (_, Some(OfflineMode::Manual), _) => Some("fresh_snapshot_waiting_for_return"),
            (_, Some(OfflineMode::Disconnected), _) => Some("fresh_snapshot_for_automatic_return"),
            (_, None, true) => Some("snapshot_recovered"),
            _ => Some("first_fresh_snapshot"),
        }
    }

    fn warning_due(&mut self, event: &'static str, now: Instant) -> bool {
        if self.last_warning.get(event).is_some_and(|last| now.saturating_duration_since(*last) < Duration::from_secs(30)) {
            return false;
        }
        self.last_warning.insert(event, now);
        true
    }
}

// Log only the validated phase and numeric fields. A snapshot also contains private reminder
// text, settings and labels, none of which belong in the normal diagnostic log.
#[cfg(debug_assertions)]
fn state_log_line(event: &'static str, reason: &'static str, elapsed: Duration, update: Option<&Update>) -> String {
    let mut line = format!("lan state: {event} reason={reason} elapsed_ms={}", elapsed.as_millis());
    if let Some(u) = update {
        use std::fmt::Write;
        let s = &u.snapshot;
        let rest = s.brk.as_ref().map_or(0, |b| b.remaining());
        let _ = write!(line, " epoch={} revision={} cycle={} phase={} work_secs={} next_break_secs={} rest_remaining_secs={}",
            u.host_epoch, u.revision, u.cycle_id, s.phase, s.work_secs, s.next_break_in, rest);
        if let Some(id) = s.break_id {
            let _ = write!(line, " break_id={id}");
        }
    } else {
        line.push_str(" snapshot=none");
    }
    line
}

#[derive(Default)]
struct HostClient {
    activity: Option<(Instant, DeviceStatus)>,
    video_request: Option<(Uuid, Instant)>,
    video_activity: Option<(Instant, Instant)>,
    sent_config: Option<u64>,
    ready_config: Option<u64>,
    upload: Option<IncomingAsset>,
}

#[derive(Serialize, Deserialize)]
struct VideoActivityRequest {
    id: Uuid,
    enabled: bool,
}

#[derive(Serialize, Deserialize)]
struct VideoActivityReply {
    request: Uuid,
    valid_ms: u64,
}

impl HostClient {
    fn accept_activity(&mut self, at: Instant, status: DeviceStatus) {
        if self.activity.is_some_and(|(seen, _)| at < seen) {
            return;
        }
        if matches!(status.presence, Presence::Locked | Presence::Sleeping | Presence::Excluded) {
            self.video_request = None;
            self.video_activity = None;
        }
        self.activity = Some((at, status));
    }

    fn accept_video_activity(&mut self, at: Instant, reply: VideoActivityReply) {
        let Some((request, sent)) = self.video_request else { return };
        if request != reply.request || at < sent || at.duration_since(sent) >= MISSED_DEVICE_STATUS {
            return;
        }
        self.video_request = None;
        // The client samples after receiving the request. Count from the earlier
        // host send time so queue and transit delays cannot extend the permit.
        let lifetime = Duration::from_millis(reply.valid_ms).min(MISSED_DEVICE_STATUS);
        let until = sent + lifetime;
        self.video_activity = (at < until).then_some((at, until));
    }
}

// The host expires occurrences even when a peer is still playing previews.
// Track only the current playback queue, without changing the wire format.
#[derive(Default)]
struct ReminderPreviews {
    until: i64,
    transient: HashSet<u64>,
}

impl ReminderPreviews {
    fn enqueue(&mut self, now: i64, id: u64, r: &crate::settings::Reminder) {
        if self.until <= now {
            self.transient.clear();
            self.until = now;
        }
        // Round up the 3.8 s / 3.9 s widgets and 2.9 s cards in reminders.html.
        self.until += match r.id.as_str() {
            "posture" | "blink" => 4,
            _ => 3,
        };
        if !r.sticky {
            self.transient.insert(id);
        }
    }

    fn allow_playback(&self, now: i64, occurrences: &mut [Occurrence], combine: bool) {
        // Include delivery and whole-second rounding, plus the optional summary.
        let end = self.until + 2 + if combine { 5 } else { 0 };
        for o in occurrences.iter_mut().filter(|o| o.expires_at > now) {
            if self.transient.contains(&o.id) {
                o.expires_at = o.expires_at.max(end);
            }
        }
    }
}

struct Runtime {
    role: String,
    group_id: String,
    group: Option<Authority>,
    replica: Option<Update>,
    shared_config: Option<ConfigSnapshot>,
    local_config: LocalConfig,
    config_session: ConfigSession,
    history: History,
    previous: Option<Core>,
    adopt_on_leave: bool,
    temporary: Option<OfflineMode>,
    tray_source: Uuid,
    accepted_tray_replica: bool,
    participating: bool,
    activity: DeviceStatus,
    clients: HashMap<Uuid, HostClient>,
    last_peer_status: Option<Instant>,
    last_authority_tick: Option<Instant>,
    observed_active: Vec<Instant>,
    clock: PresenceClock,
    clock_anchor: (Instant, i64),
    last_tick: Option<i64>,
    received: Option<SnapshotReceipt>,
    last_snapshot: Instant,
    one_way_delay: Duration,
    last_heartbeat: Option<(u64, Instant)>,
    last_sent_activity: Option<DeviceStatus>,
    last_checkpoint: Instant,
    #[cfg(debug_assertions)]
    diagnostics: ClientStateLog,
    incomplete: bool,
    sound_session: Option<Uuid>,
    shown: Option<(u64, Instant)>,
    dismissed_break: Option<u64>,
    prebreak: bool,
    seen_occurrences: HashSet<u64>,
    reminder_previews: ReminderPreviews,
    sent_event: u64,
    received_event: u64,
    pending: HashMap<String, PendingReply>,
    error: Option<String>,
    download: Option<IncomingAsset>,
    missing_assets: Vec<AssetRef>,
}

impl Runtime {
    fn new() -> Self {
        let now = Instant::now();
        Self {
            role: "standalone".into(),
            group_id: String::new(),
            group: None,
            replica: None,
            shared_config: None,
            local_config: LocalConfig::default(),
            config_session: ConfigSession::default(),
            history: History::default(),
            previous: None,
            adopt_on_leave: false,
            temporary: None,
            tray_source: Uuid::new_v4(),
            accepted_tray_replica: false,
            participating: true,
            activity: DeviceStatus::default(),
            clients: HashMap::new(),
            last_peer_status: None,
            last_authority_tick: None,
            observed_active: Vec::new(),
            clock: PresenceClock::new(),
            clock_anchor: (now, engine::now_epoch()),
            last_tick: None,
            received: None,
            last_snapshot: now,
            one_way_delay: Duration::ZERO,
            last_heartbeat: None,
            last_sent_activity: None,
            last_checkpoint: now,
            #[cfg(debug_assertions)]
            diagnostics: ClientStateLog::default(),
            incomplete: false,
            sound_session: None,
            shown: None,
            dismissed_break: None,
            prebreak: false,
            seen_occurrences: HashSet::new(),
            reminder_previews: ReminderPreviews::default(),
            sent_event: 0,
            received_event: 0,
            pending: HashMap::new(),
            error: None,
            download: None,
            missing_assets: Vec::new(),
        }
    }

    fn begin_config_session(&mut self, session: Uuid) {
        if self.config_session.session != Some(session) {
            self.config_session = ConfigSession { session: Some(session), ..Default::default() };
            self.download = None;
        }
    }

    fn disconnect_client_session(&mut self, session: Option<Uuid>) {
        self.pending.retain(|_, reply| session.is_some_and(|id| reply.session != id));
        if session.is_none() || self.config_session.session == session {
            self.config_session = ConfigSession::default();
            self.download = None;
        }
        if session.is_none() || self.received.is_some_and(|receipt| Some(receipt.session) == session) {
            #[cfg(debug_assertions)]
            self.observe_gap("transport_disconnected", Instant::now());
            self.received = None;
        }
    }

    fn take_reply(&mut self, id: &str, session: Uuid) -> Option<PendingReply> {
        if self.pending.get(id).is_some_and(|reply| reply.session == session) {
            self.pending.remove(id)
        } else {
            None
        }
    }

    fn active_client(&self) -> bool {
        self.role == "client" && self.temporary.is_none()
    }

    fn tray_authority(&self) -> Option<(u64, u64, Option<u64>)> {
        if self.temporary.is_some() {
            return None;
        }
        self.group.as_ref().map(|g| (g.host_epoch, g.cycle_id, g.break_id))
            .or_else(|| self.replica.as_ref().filter(|_| self.active_client())
                .map(|u| (u.host_epoch, u.cycle_id, u.snapshot.break_id)))
    }

    fn tray_source(&self) -> String {
        let epoch = self.tray_authority().map_or(0, |(epoch, _, _)| epoch);
        self.tray_epoch_source(epoch)
    }

    fn tray_epoch_source(&self, epoch: u64) -> String {
        format!("{}:{epoch}", self.tray_source)
    }

    fn tray_context(&self, core: &Core, snapshot: &Snapshot) -> TrayActionContext {
        let (epoch, cycle_id, break_id) = self.tray_authority()
            .unwrap_or((0, core.e.tray_cycle_id, snapshot.break_id));
        TrayActionContext {
            source: self.tray_source(),
            session: self.received.filter(|_| self.active_client()).map(|receipt| receipt.session),
            epoch,
            cycle_id,
            break_id,
            target: snapshot.into(),
        }
    }

    fn tray_snapshot(&self, core: &Core) -> Snapshot {
        let mut snapshot = if self.active_client() {
            self.replica.as_ref().map_or_else(|| core.snapshot(), |u| u.snapshot.clone())
        } else {
            core.snapshot()
        };
        if self.temporary.is_some() && core.offline_break_is_inherited() {
            snapshot.break_id = self.shown.map(|(id, _)| id);
        }
        snapshot
    }

    fn tray_ready(&self) -> bool {
        !self.active_client() || self.accepted_tray_replica
    }

    fn tray_can_close_overlay(&self, context: &TrayActionContext, has_local_overlay: impl FnOnce() -> bool) -> bool {
        self.tray_ready() && context.target.phase == "break" && match context.break_id {
            Some(id) => self.dismissed_break != Some(id),
            None => self.role == "standalone" || self.temporary.is_some(),
        } && has_local_overlay()
    }

    fn tray_can_act(&self, network: &lan::LanStatus, session: Option<Uuid>) -> bool {
        self.tray_ready() && (self.temporary.is_some() || self.role == "standalone"
            || (self.role == "host" && network.members.is_empty() && self.group.is_some())
            || (self.connection(network) == "connected" && (!self.active_client()
                || self.received.is_some_and(|receipt| Some(receipt.session) == session))))
    }

    fn live(&self) -> bool {
        self.received.is_some_and(|receipt| receipt.at.elapsed() < STALE)
    }

    fn snapshot_age(&self, now: Instant) -> Duration {
        now.saturating_duration_since(self.last_snapshot)
    }

    fn projection_age(&self, now: Instant) -> Duration {
        (self.snapshot_age(now).saturating_add(self.one_way_delay)).min(STALE)
    }

    fn should_fall_back(&self, now: Instant) -> bool {
        self.temporary.is_none() && match self.role.as_str() {
            "host" => self.last_peer_status.is_some_and(|seen| now.saturating_duration_since(seen) >= STALE),
            "client" => !self.group_id.is_empty() && self.snapshot_age(now) >= STALE,
            _ => false,
        }
    }

    fn host_gap(&self, status: &lan::LanStatus, now: Instant) -> bool {
        self.role == "host" && !status.members.is_empty() && !status.members.iter().any(|member| {
            self.fresh_client(member.session, now, MISSED_DEVICE_STATUS).is_some()
        })
    }

    fn fresh_client(&self, session: Option<Uuid>, now: Instant, limit: Duration) -> Option<DeviceStatus> {
        let client = self.clients.get(&session?)?;
        let (seen, mut activity) = client.activity?;
        if now.saturating_duration_since(seen) >= limit {
            return None;
        }
        if client.video_activity.is_some_and(|(sampled, until)| {
            now < until && (activity.presence == Presence::Idle
                || (activity.presence == Presence::Unknown && sampled >= seen))
        }) {
            activity.presence = Presence::Active(engine::AWAY_SECS - 1);
        }
        Some(activity)
    }

    fn member_activity<'a>(&'a self, status: &'a lan::LanStatus, now: Instant) -> impl Iterator<Item = (Option<Uuid>, DeviceStatus)> + Clone + 'a {
        status.members.iter().map(move |member| {
            (member.session, self.fresh_client(member.session, now, MISSED_DEVICE_STATUS).unwrap_or_default())
        })
    }

    fn sound_recipient(&self, peers: impl Iterator<Item = (Option<Uuid>, DeviceStatus)>) -> Option<Uuid> {
        let rank = |device: DeviceStatus| {
            if !device.can_present() || device.protection.is_some_and(Protection::suppress_overlay) {
                return None;
            }
            Some(match device.presence {
                Presence::Active(idle) => idle,
                _ => u64::MAX,
            })
        };
        let local = rank(self.activity);
        peers.filter_map(|(id, activity)| Some((id?, rank(activity)?)))
            .filter(|&(_, idle)| local.is_none_or(|local| idle < local))
            .min_by_key(|&(_, idle)| idle)
            .map(|(id, _)| id)
    }

    fn can_host_return(&self, status: &lan::LanStatus, now: Instant) -> bool {
        if self.role != "host" || self.temporary != Some(OfflineMode::Disconnected) {
            return false;
        }
        let revision = self.config_revision();
        status.members.is_empty() || status.members.iter().filter_map(|member| member.session).any(|id| {
            self.fresh_client(Some(id), now, STALE).is_some()
                && revision.is_some()
                && self.clients[&id].ready_config == revision
        })
    }

    fn sync_view(&self, status: &lan::LanStatus) -> SyncView {
        let connection = self.connection(status);
        let from_host = self.replica.as_ref().and_then(|update| update.snapshot.sync.as_ref());
        let mut members = from_host.filter(|view| !view.members.is_empty())
            .map_or_else(|| {
                let mut members = status.members.clone();
                members.insert(0, lan::MemberStatus {
                    peer: lan::Peer { device_id: status.device_id.clone(), name: status.device_name.clone() },
                    online: true,
                    last_sync: None,
                    session: None,
                });
                members
            }, |view| view.members.clone());
        if matches!(self.role.as_str(), "client") && !self.live() {
            for member in &mut members {
                member.online = member.peer.device_id == status.device_id;
            }
        }
        SyncView {
            connection: connection.into(),
            incomplete: self.incomplete,
            devices: members.iter().filter(|m| m.online).count() as u8,
            total_devices: members.len() as u8,
            members,
        }
    }

    fn authority_break_id(&self) -> Option<u64> {
        self.group.as_ref().map_or_else(
            || self.replica.as_ref().and_then(|u| u.snapshot.break_id), |group| group.break_id)
    }

    fn sample_local_activity(
        &mut self,
        screen: Option<(bool, bool)>,
        input: Option<u64>,
        video_active: bool,
        protection: Option<Protection>,
        now: Instant,
    ) {
        let presence = if !self.participating {
            Presence::Excluded
        } else {
            match screen {
                Some((_, true)) => Presence::Sleeping,
                Some((true, _)) => Presence::Locked,
                Some(_) => match input {
                    Some(idle) if idle < engine::AWAY_SECS => Presence::Active(idle),
                    _ if video_active => Presence::Active(engine::AWAY_SECS - 1),
                    Some(_) => Presence::Idle,
                    None => Presence::Unknown,
                },
                None => Presence::Unknown,
            }
        };
        self.activity = DeviceStatus { presence, protection };
        self.observe_local_activity(now);
    }

    fn report_device_status(&mut self, frame: u64, now: Instant, send: impl FnOnce(DeviceStatus) -> bool) {
        let activity = self.peer_device_status();
        let changed = self.last_sent_activity.map_or(true, |old| {
            std::mem::discriminant(&old.presence) != std::mem::discriminant(&activity.presence)
                || old.protection != activity.protection
        });
        // A one-second ticker may run slightly earlier on its second frame.
        // Waiting for another frame would consume the host's entire freshness
        // margin and interrupt a continuous idle period. Also send after a stall.
        let due = self.last_heartbeat.map_or(true, |(last_frame, sent)| {
            frame.saturating_sub(last_frame) >= DEVICE_STATUS_INTERVAL.as_secs()
                || now.saturating_duration_since(sent) >= DEVICE_STATUS_INTERVAL
        });
        if (changed || due) && send(activity) {
            self.last_heartbeat = Some((frame, now));
            self.last_sent_activity = Some(activity);
        }
    }

    fn peer_device_status(&self) -> DeviceStatus {
        if self.temporary.is_some() {
            // Exclude offline activity from shared statistics while retaining the
            // real screen state for the frame that restores shared presentation.
            DeviceStatus { presence: Presence::Excluded, ..self.activity }
        } else {
            self.activity
        }
    }

    fn observe_local_activity(&mut self, now: Instant) {
        self.observed_active.retain(|sample| now.saturating_duration_since(*sample) <= STALE);
        if self.temporary.is_none() && matches!(self.activity.presence, Presence::Active(_)) && self.activity.protection.is_none() {
            self.observed_active.push(now);
        }
    }

    fn observed_work_since(&self, confirmed: Instant) -> u64 {
        self.observed_active.iter().filter(|sample| **sample > confirmed).count() as u64
    }

    fn accepts_snapshot(&self, update: &Update, receipt: SnapshotReceipt, session: Option<Uuid>, now: Instant) -> bool {
        self.role == "client"
            && Some(receipt.session) == session
            && now.saturating_duration_since(receipt.at) < STALE
            && update.group_id == self.group_id
            && self.replica.as_ref().is_none_or(|previous| {
                (update.host_epoch, update.revision) > (previous.host_epoch, previous.revision)
            })
    }

    fn can_return(&self, mode: OfflineMode, session: Option<Uuid>, now: Instant) -> bool {
        if self.temporary != Some(mode) || self.config_session.session != session || !self.config_reconciled() {
            return false;
        }
        let fresh = |receipt: SnapshotReceipt| {
            Some(receipt.session) == session && now.saturating_duration_since(receipt.at) < STALE
        };
        match self.role.as_str() {
            "client" => self.received.is_some_and(fresh)
                && self.replica.as_ref().zip(self.shared_config.as_ref()).is_some_and(|(snapshot, config)| {
                    config.host_epoch == snapshot.host_epoch && config.revision >= snapshot.config_revision
                }),
            _ => false,
        }
    }

    #[cfg(debug_assertions)]
    fn observe_gap(&mut self, reason: &'static str, now: Instant) {
        if self.active_client() && self.received.is_some() && self.diagnostics.start_gap() {
            super::log_info!("{}", state_log_line("projection_started", reason, self.snapshot_age(now), self.replica.as_ref()));
        }
    }

    #[cfg(debug_assertions)]
    fn warn_state(&mut self, event: &'static str, reason: &'static str) {
        let now = Instant::now();
        if self.diagnostics.warning_due(event, now) {
            super::log_warn!("{}", state_log_line(event, reason, self.snapshot_age(now), self.replica.as_ref()));
        }
    }

    #[cfg(debug_assertions)]
    fn finish_overlay_log(&mut self, reason: &'static str) {
        if let Some((id, deadline)) = self.diagnostics.inherited_overlay.take() {
            super::log_info!("lan state: inherited_overlay_finished reason={reason} break_id={id} remaining_ms={}",
                deadline.saturating_duration_since(Instant::now()).as_millis());
        }
    }

    fn update_break_overlay(
        &mut self,
        id: Option<u64>,
        break_info: Option<&engine::BreakInfo>,
        presentable: bool,
        retain_offline_overlay: bool,
        quiet: bool,
        effects: &mut Vec<Effect>,
    ) -> bool {
        let mut notify = false;
        // Loss of authority must not open a new overlay or extend an existing
        // one. The already-visible overlay may finish at its original deadline.
        if self.shown.is_some_and(|(shown, deadline)| {
            Some(shown) != id || (!presentable && !retain_offline_overlay) || quiet || Instant::now() >= deadline
        }) {
            #[cfg(debug_assertions)]
            self.finish_overlay_log("authority_or_presentation_changed");
            effects.insert(0, Effect::EndBreak { delay_ms: 0 });
            if let Some((shown, deadline)) = self.shown.take() {
                if Some(shown) == id && (presentable || Instant::now() >= deadline) {
                    self.dismissed_break = Some(shown);
                    notify = quiet && Instant::now() < deadline;
                }
            }
        }
        if let (Some(id), Some(b)) = (id, break_info) {
            if presentable
                && self.shown.is_none()
                && self.dismissed_break != Some(id)
                && b.remaining() > 0
            {
                if quiet {
                    self.dismissed_break = Some(id);
                    notify = true;
                } else {
                    self.shown = Some((
                        id,
                        Instant::now() + Duration::from_secs(b.remaining().min(86_400)),
                    ));
                    effects.push(Effect::StartBreak);
                }
            }
        }
        notify
    }

    fn accepts_offline_action(&self, core: &Core, break_id: Option<u64>, occurrence_id: Option<u64>) -> bool {
        occurrence_id.is_none() && break_id.is_none_or(|id| core.offline_break_is_inherited()
            && self.shown.is_some_and(|(shown, _)| shown == id))
    }

    fn offline_core(&self, settings: Settings, stats: Stats, now: Instant) -> Core {
        let mut next = Core::new(settings, stats);
        if let Some(update) = &self.replica {
            let mut elapsed = self.snapshot_age(now).saturating_add(self.one_way_delay);
            if let (Some((id, deadline)), Some(b)) = (self.shown, &update.snapshot.brk) {
                if update.snapshot.break_id == Some(id) {
                    elapsed = elapsed.max(Duration::from_secs(b.remaining())
                        .saturating_sub(deadline.saturating_duration_since(now)));
                }
            }
            next.resume_offline(update.cadence.as_ref(), &update.snapshot, update.server_time_ms, elapsed);
            next.continue_observed_work(&update.snapshot, self.observed_work_since(self.last_snapshot));
        } else if let Some(previous) = &self.previous {
            let mut snapshot = previous.snapshot();
            snapshot.brk = None;
            next.resume_offline(Some(&previous.offline_cadence()), &snapshot, 0, Duration::ZERO);
        }
        next
    }

    fn connection(&self, status: &lan::LanStatus) -> &'static str {
        if self.temporary.is_some() {
            "temporary_standalone"
        } else if self.host_gap(status, Instant::now()) {
            "reconnecting"
        } else if status.role == "client" && status.online
            && (!self.live() || self.snapshot_age(Instant::now()) >= MISSED_SNAPSHOT) {
            "reconnecting"
        } else {
            status.connection
        }
    }

    fn config_revision(&self) -> Option<u64> {
        self.group
            .as_ref()
            .map(|g| g.config_revision)
            .or_else(|| self.shared_config.as_ref().map(|config| config.revision))
    }

    fn config_epoch(&self) -> Option<u64> {
        self.group
            .as_ref()
            .map(|g| g.host_epoch)
            .or_else(|| self.shared_config.as_ref().map(|c| c.host_epoch))
    }

    fn config_assets(&self) -> &[VersionedAsset] {
        self.local_config.group.as_ref().map_or(&[], |group| &group.assets)
    }

    fn config_reconciled(&self) -> bool {
        self.config_session.ready_revision.is_some()
            && self.config_session.ready_revision == self.config_revision()
    }

    fn request_id(&self) -> String {
        Uuid::new_v4().to_string()
    }

    fn clock_now(&self) -> i64 {
        self.clock_anchor.1 + self.clock_anchor.0.elapsed().as_secs() as i64
    }

    fn planned_clock_secs(&self) -> Option<i64> {
        #[cfg(target_os = "macos")]
        {
            // Unlike Rust's Instant on Darwin, this clock includes system sleep.
            // Only wall-clock change detection needs that elapsed time.
            let mut time = libc::timespec { tv_sec: 0, tv_nsec: 0 };
            let status = unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC_RAW, &mut time) };
            (status == 0).then_some(time.tv_sec)
        }
        #[cfg(not(target_os = "macos"))]
        {
            Some(self.clock_now())
        }
    }

    fn break_control(&self, action: lan::BreakScreenAction) -> Option<lan::BreakScreenControl> {
        let (host_epoch, break_id, revision) = if let Some(g) = &self.group {
            g.engine.brk.as_ref()?;
            (g.host_epoch, g.break_id?, g.revision)
        } else {
            let u = self.replica.as_ref().filter(|_| self.active_client())?;
            u.snapshot.brk.as_ref()?;
            (u.host_epoch, u.snapshot.break_id?, u.revision)
        };
        Some(lan::BreakScreenControl {
            group_id: self.group_id.clone(),
            host_epoch,
            break_id,
            revision,
            action,
        })
    }

    fn accepts_screen_control(&self, incoming: &lan::BreakScreenControl) -> bool {
        if !self.participating {
            return false;
        }
        self.matches_screen_control(incoming)
    }

    fn matches_screen_control(&self, incoming: &lan::BreakScreenControl) -> bool {
        if self.temporary.is_some() || (self.active_client() && !self.live()) {
            return false;
        }
        let Some(current) = self.break_control(incoming.action) else {
            return false;
        };
        current.group_id == incoming.group_id
            && current.host_epoch == incoming.host_epoch
            && current.break_id == incoming.break_id
            && current.revision.abs_diff(incoming.revision) <= STALE.as_secs()
    }

    fn can_notify_break_peer(&self, session: Uuid, tray_context: Option<&TrayActionContext>) -> bool {
        if !self.participating || self.temporary.is_some() {
            return false;
        }
        if self.active_client() {
            return self.received.is_some_and(|receipt| receipt.session == session && receipt.at.elapsed() < STALE)
                && tray_context.is_none_or(|context| context.session == Some(session));
        }
        self.fresh_client(Some(session), Instant::now(), MISSED_DEVICE_STATUS).is_some()
    }

}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Control {
    Host {
        device_name: Option<String>,
        ip: Option<String>,
        port: Option<u16>,
    },
    Join {
        ip: String,
        connection_key: String,
        device_name: Option<String>,
    },
    PairCode,
    Revoke { device_id: String },
    Reconnect {
        ip: String,
        port: u16,
    },
    Participate {
        participating: bool,
    },
    Temporary,
    Return,
    Leave {
        restore_previous: bool,
    },
}

#[derive(Clone, Serialize, Deserialize)]
struct ConfigSnapshot {
    group_id: String,
    host_epoch: u64,
    revision: u64,
    entries: SettingEntries,
    assets: Vec<VersionedAsset>,
}

impl From<&Authority> for ConfigSnapshot {
    fn from(group: &Authority) -> Self {
        Self {
            group_id: group.group_id.clone(),
            host_epoch: group.host_epoch,
            revision: group.config_revision,
            entries: group.setting_entries.clone(),
            assets: group.setting_assets.clone().unwrap_or_default(),
        }
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct VersionedAsset {
    asset: AssetRef,
    revision: u64,
    modified_at_ms: i64,
}

#[derive(Clone, Serialize, Deserialize)]
struct AssetEdit {
    key: AssetKey,
    content: Option<AssetRef>,
}

impl AssetEdit {
    fn setting_key(&self) -> String {
        match &self.key {
            AssetKey::Background => "has_image".into(),
            AssetKey::Css => CSS_SETTING_KEY.into(),
            AssetKey::Sound(id) => format!("custom_sounds#{id}"),
        }
    }

    fn setting_value(&self, settings: &Settings) -> Value {
        match &self.key {
            AssetKey::Background => Value::Bool(settings.has_image),
            AssetKey::Css => Value::String(settings.break_css.clone()),
            AssetKey::Sound(id) => settings.custom_sounds.iter().find(|item| &item.id == id)
                .map(|item| json!(item)).unwrap_or(Value::Null),
        }
    }
}

#[derive(Serialize, Deserialize)]
struct ConfigUpdate {
    group_id: String,
    host_epoch: u64,
    request_id: String,
    changes: SettingEntries,
    asset: Option<AssetEdit>,
}

#[derive(Serialize, Deserialize)]
struct AssetRequest {
    asset: AssetRef,
    index: usize,
}

#[derive(Serialize, Deserialize)]
struct AssetUpload {
    group_id: String,
    host_epoch: u64,
    request_id: String,
    chunk: WireChunk,
}

struct IncomingAsset {
    asset: AssetRef,
    assembly: Assembly,
    next_index: usize,
    requested_at: Option<Instant>,
}

impl IncomingAsset {
    fn new(asset: AssetRef) -> Result<Self, String> {
        let assembly = Assembly::new(&asset)?;
        Ok(Self {
            asset,
            assembly,
            next_index: 0,
            requested_at: None,
        })
    }

    fn push(&mut self, chunk: WireChunk) -> Result<bool, String> {
        let index = chunk.index;
        let done = self.assembly.push(chunk)?;
        self.next_index = self.next_index.max(index.saturating_add(1));
        self.requested_at = None;
        Ok(done)
    }
}

impl LanApp {
    pub fn new(dir: PathBuf, settings_path: &std::path::Path) -> Self {
        let mut runtime = Runtime::new();
        runtime.local_config = lan_state::read::<SettingsFileMetadata>(settings_path)
            .map(|file| file.config)
            .unwrap_or_default();
        Self {
            network: lan::Lan::new(dir.clone()),
            dir,
            runtime: Mutex::new(runtime),
            presentation: Mutex::new(()),
        }
    }

    pub fn has_saved_group(&self) -> bool {
        !self.network.status().group_id.is_empty()
    }

    fn group_path(&self, group_id: &str, name: &str) -> PathBuf {
        let id = uuid::Uuid::parse_str(group_id).unwrap_or_else(|_| uuid::Uuid::nil());
        self.dir.join("lan-groups").join(id.to_string()).join(name)
    }

    fn temporary_path(&self, group_id: &str) -> PathBuf {
        self.group_path(group_id, "offline-history.json")
    }

    fn progress_path(&self, role: &str, group_id: &str) -> PathBuf {
        self.group_path(group_id, if role == "host" { "host-offline-v1.json" } else { "client-progress-v1.json" })
    }

    fn save_client(&self, runtime: &Runtime, core: &Core, offline: Option<OfflineMode>) -> Result<(), String> {
        let saved_ms = chrono::Utc::now().timestamp_millis();
        let age = runtime.snapshot_age(Instant::now()).saturating_add(runtime.one_way_delay);
        let checkpoint = ClientCheckpoint {
            group_id: runtime.group_id.clone(),
            latest: runtime.replica.clone(),
            snapshot_received_local_ms: saved_ms.saturating_sub(i64::try_from(age.as_millis()).unwrap_or(i64::MAX)),
            authority_cycle_id: runtime.group.as_ref().map(|group| group.cycle_id),
            offline: offline.map(|mode| OfflineProgress {
                mode,
                snapshot: core.snapshot(),
                cadence: core.offline_cadence(),
                saved_ms,
                inherited_break: core.offline_break_is_inherited(),
                settings: SettingEntries::default(),
                assets: Vec::new(),
            }),
        };
        lan_state::write(&self.progress_path(&runtime.role, &runtime.group_id), &checkpoint)
            .map_err(|e| format!("Cannot save offline progress: {e}"))
    }

    fn asset_root(&self, group_id: &str) -> PathBuf {
        self.group_path(group_id, "assets")
    }

    fn seed_assets(&self, group: &Authority, settings: &Settings) -> Vec<VersionedAsset> {
        let root = self.asset_root(&group.group_id);
        let keys = AssetKey::from_settings(settings).unwrap_or_default();
        keys.into_iter()
            .filter_map(|key| {
                let result =
                    setting_assets::read_asset(&self.dir, &key).and_then(|(asset, bytes)| {
                        asset.write_content(&asset.cache_dir(&root)?, &bytes)?;
                        Ok(asset)
                    });
                match result {
                    Ok(asset) => Some(VersionedAsset {
                        asset,
                        revision: group.config_revision,
                        modified_at_ms: group.setting_entries.updated_at(),
                    }),
                    Err(_error) => {
                        super::log_warn!("couldn't copy a LAN settings asset: {_error}");
                        None
                    }
                }
            })
            .collect()
    }

    pub fn asset_path(&self, key: &AssetKey) -> Option<PathBuf> {
        let runtime = self.runtime.lock().unwrap();
        if runtime.role == "standalone" {
            return key.path(&self.dir).ok();
        }
        let asset = &runtime
            .config_assets()
            .iter()
            .find(|entry| &entry.asset.key == key)?
            .asset;
        key.path(&asset.cache_dir(&self.asset_root(&runtime.group_id)).ok()?)
            .ok()
    }

    fn adopt_assets(&self, runtime: &Runtime, settings: &mut Settings) {
        let root = self.asset_root(&runtime.group_id);
        for key in AssetKey::from_settings(settings).unwrap_or_default() {
            let copied = runtime
                .config_assets()
                .iter()
                .find(|entry| entry.asset.key == key)
                .is_some_and(|entry| {
                    let asset = &entry.asset;
                    asset
                        .cache_dir(&root)
                        .and_then(|dir| setting_assets::read_asset(&dir, &key))
                        .and_then(|(_, bytes)| asset.write_content(&self.dir, &bytes))
                        .is_ok()
                });
            if !copied {
                match key {
                    AssetKey::Background => {
                        settings.has_image = false;
                        if settings.background == "image" {
                            settings.background = "blur".into();
                        }
                    }
                    AssetKey::Css => settings.break_css.clear(),
                    AssetKey::Sound(id) => super::remove_custom_sound_settings(settings, &id),
                }
            }
        }
    }

    pub fn resume(&self, app: &AppHandle) {
        if let Err(error) = self.ensure_role(app) {
            self.runtime.lock().unwrap().error = Some(error);
            return;
        }
        // Open the saved LAN endpoint away from the main thread.
        let network = self.network.clone();
        let app = app.clone();
        std::thread::spawn(move || {
            let _result = network.resume();
            #[cfg(debug_assertions)]
            if let Err(error) = &_result {
                let reason = if error == lan::REPAIR_REQUIRED {
                    "new_connection_key_required"
                } else {
                    "transport_unavailable"
                };
                super::log_warn!("lan state: startup_resume_failed reason={reason}");
            }
            let _ = app.emit("sync-status", ());
        });
    }

    fn prepare_group_settings(
        &self,
        group_id: &str,
        settings: &Settings,
        config: &mut LocalConfig,
    ) -> Result<bool, String> {
        // A saved membership resumes with shared settings already applied. Only
        // an explicit new join has fresh local settings to save for a later leave.
        if config.group.as_ref().is_some_and(|group| group.id == group_id) {
            return Ok(false);
        }
        config.group = None;
        let backup = self.group_path(group_id, "prejoin-settings.json");
        lan_state::write(&backup, &SettingsFile { settings, config })
            .map_err(|error| format!("Cannot back up pre-join settings: {error}"))?;
        config.group = Some(GroupSettings { id: group_id.to_owned(), ..Default::default() });
        Ok(true)
    }

    // Preserve the original single-Mac timer and history while sharing the effective settings.
    fn ensure_role(&self, app: &AppHandle) -> Result<(), String> {
        let status = self.network.status();
        let mut runtime = self.runtime.lock().unwrap();
        let role = if status.role == "client" && status.group_id.is_empty() {
            "standalone"
        } else {
            &status.role
        };
        if runtime.role == role {
            return Ok(());
        }
        let st = state(app);
        let mut core = st.core.lock().unwrap();
        let mut config = runtime.local_config.clone();
        let new_group = role != "standalone"
            && self.prepare_group_settings(&status.group_id, &core.settings, &mut config)?;
        match role {
            "host" => {
                let group_id = status.group_id.clone();
                if group_id.is_empty() {
                    return Err("Missing group identity".into());
                }
                let path = self.group_path(&group_id, "authority-v1.json");
                let mut authority = match lan_state::read::<Authority>(&path) {
                    Ok(group) if group.group_id == group_id => group,
                    Ok(_) => new_authority(group_id, &core.settings),
                    Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                        new_authority(group_id, &core.settings)
                    }
                    Err(err) => return Err(format!("Cannot read group data: {err}")),
                };
                let mut active = Core::new(core.settings.clone(), authority.stats.clone());
                let group = config.group.as_mut().unwrap();
                if !new_group && !group.entries.is_empty() {
                    group.entries.apply_to(&mut active.settings)?;
                    if authority.setting_entries != group.entries
                        || authority.setting_assets.as_deref() != Some(group.assets.as_slice())
                    {
                        Self::advance_config(&mut authority, group, &active.settings)?;
                    }
                } else {
                    authority.config.apply_to(&mut active.settings);
                    if !path.exists() {
                        authority.setting_entries = config.versions.seed_shared(
                            &active.settings, chrono::Utc::now().timestamp_millis());
                    }
                }
                if authority.setting_entries.is_empty() {
                    authority.setting_entries = SettingEntries::from_settings(
                        &active.settings,
                        authority.config_revision,
                        authority.saved_at.saturating_mul(1000),
                    );
                }
                authority.setting_entries.apply_to(&mut active.settings)?;
                if authority.setting_assets.is_none() {
                    authority.setting_assets = Some(self.seed_assets(&authority, &active.settings));
                }
                group.entries = authority.setting_entries.clone();
                group.assets = authority.setting_assets.clone().unwrap_or_default();
                config.versions.adopt_shared(&group.entries);
                self.store_settings(app, &active.settings, &config)?;
                // Returning to the group advances its cycle before clearing the offline
                // checkpoint. Ignore an earlier checkpoint if the process stopped between writes.
                let offline = lan_state::read::<ClientCheckpoint>(&self.progress_path("host", &authority.group_id))
                    .ok()
                    .and_then(|cache| cache.into_host_offline(&authority));
                if let Some(progress) = offline {
                    let since = chrono::Utc::now().timestamp_millis().saturating_sub(progress.saved_ms).max(0) as u64;
                    active.stats = Stats::load(&self.temporary_path(&authority.group_id));
                    active.restore_offline_checkpoint(&progress.cadence, &progress.snapshot, progress.saved_ms,
                        Duration::from_millis(since), progress.inherited_break);
                    runtime.temporary = Some(progress.mode);
                    #[cfg(debug_assertions)]
                    super::log_info!("lan state: checkpoint_loaded role=host reason=offline_progress elapsed_ms={since}");
                } else {
                    active.group_zone = Some(authority.time_zone.clone());
                    active.group_now = Some(runtime.clock_now());
                    active.e = authority.engine.clone();
                    let wall_now = engine::now_epoch();
                    let downtime = wall_now.saturating_sub(authority.saved_at).max(0) as u64;
                    if let Some(remaining) = authority.pause_remaining {
                        authority.pause_remaining = active.restore_group_pause(remaining, downtime);
                    }
                    active.recover_group_break(downtime);
                    if active.e.brk.is_none() {
                        if let Some(id) = authority.break_id.take() {
                            authority.event("break_interrupted", id);
                        }
                    }
                    authority.engine = active.e.clone();
                    authority.saved_at = wall_now;
                }
                authority.host_epoch = authority
                    .host_epoch
                    .checked_add(1)
                    .ok_or("Host epoch exhausted")?;
                lan_state::write(&path, &authority)
                    .map_err(|e| format!("Cannot save group: {e}"))?;
                core.stats.save(&st.paths.stats);
                core.saved_state().save(&st.paths.state);
                let now = Instant::now();
                runtime.last_authority_tick = Some(now);
                runtime.last_peer_status = (!status.members.is_empty()).then_some(now);
                runtime.previous = Some(std::mem::replace(&mut *core, active));
                runtime.group = Some(authority);
            }
            "client" => {
                let mut active = Core::new(core.settings.clone(), Stats::default());
                runtime.last_snapshot = Instant::now();
                let group = config.group.as_mut().unwrap();
                if let Ok(cache) = lan_state::read::<ConfigSnapshot>(
                    &self.group_path(&status.group_id, "settings-v2.json"),
                ) {
                    if cache.group_id == status.group_id {
                        if new_group {
                            cache.entries.apply_to(&mut active.settings)?;
                            group.entries = cache.entries.clone();
                            group.assets = cache.assets.clone();
                        }
                        runtime.shared_config = Some(cache);
                    }
                }
                let progress_path = self.group_path(&status.group_id, "client-progress-v1.json");
                let progress = lan_state::read::<ClientCheckpoint>(&progress_path);
                #[cfg(debug_assertions)]
                if let Err(error) = &progress {
                    if error.kind() != std::io::ErrorKind::NotFound {
                        runtime.warn_state("checkpoint_load_failed", "read_or_decode");
                    }
                }
                if let Ok(cache) = progress {
                    if cache.group_id == status.group_id {
                        runtime.replica = cache.latest.filter(|u| u.group_id == status.group_id);
                        if runtime.replica.is_some() {
                            runtime.one_way_delay = Duration::from_millis(chrono::Utc::now().timestamp_millis()
                                .saturating_sub(cache.snapshot_received_local_ms).max(0) as u64);
                        }
                        if let Some(progress) = cache.offline {
                            let since = chrono::Utc::now().timestamp_millis().saturating_sub(progress.saved_ms).max(0) as u64;
                            if new_group && !progress.settings.is_empty() {
                                let base = active.settings.clone();
                                progress.settings.apply_to(&mut active.settings)?;
                                group.load_legacy_offline(&base, &active.settings, progress.assets,
                                    progress.saved_ms, &status.device_id)?;
                            }
                            active.stats = Stats::load(&self.temporary_path(&status.group_id));
                            active.restore_offline_checkpoint(&progress.cadence, &progress.snapshot,
                                progress.saved_ms, Duration::from_millis(since), progress.inherited_break);
                            runtime.temporary = Some(progress.mode);
                        }
                        #[cfg(debug_assertions)]
                        {
                            let mode = if runtime.temporary.is_some() { "offline_progress" } else { "shared_progress" };
                            super::log_info!("{}", state_log_line("checkpoint_loaded", mode, runtime.one_way_delay, runtime.replica.as_ref()));
                        }
                    } else {
                        #[cfg(debug_assertions)]
                        runtime.warn_state("checkpoint_load_failed", "membership_mismatch");
                    }
                }
                core.stats.save(&st.paths.stats);
                core.saved_state().save(&st.paths.state);
                config.versions.adopt_shared(&group.entries);
                self.store_settings(app, &active.settings, &config)?;
                runtime.previous = Some(std::mem::replace(&mut *core, active));
                if let Ok(cache) = lan_state::read::<History>(
                    &self.group_path(&status.group_id, "history-v1.json"),
                ) {
                    if cache.group_id == status.group_id {
                        runtime.history = cache;
                    }
                }
            }
            _ => {
                if runtime.temporary.is_some() {
                    core.stats.save(&self.temporary_path(&runtime.group_id));
                    let _saved = self.save_client(&runtime, &core, None);
                    #[cfg(debug_assertions)]
                    if _saved.is_err() {
                        runtime.warn_state("checkpoint_save_failed", "leave_offline_mode");
                    }
                }
                if runtime.previous.is_some() {
                    let mut settings = core.settings.clone();
                    if runtime.adopt_on_leave {
                        self.adopt_assets(&runtime, &mut settings);
                    } else {
                        let backup = self.group_path(&runtime.group_id, "prejoin-settings.json");
                        settings = Settings::load(&backup);
                        config = lan_state::read::<SettingsFileMetadata>(&backup)
                            .map_err(|error| format!("Cannot restore pre-join settings: {error}"))?.config;
                    }
                    config.group = None;
                    self.store_settings(app, &settings, &config)?;
                    let mut previous = runtime.previous.take().unwrap();
                    previous.settings = settings;
                    *core = previous;
                }
                *runtime = Runtime::new();
            }
        }
        runtime.role = role.into();
        runtime.group_id = status.group_id;
        runtime.local_config = config;
        drop(core);
        drop(runtime);
        super::end_break_windows(app, 0);
        super::close_heads_up(app);
        super::refresh_local_settings(app);
        Ok(())
    }

    pub fn get_snapshot(&self, app: &AppHandle) -> Snapshot {
        // The role lock precedes the Core lock throughout this module.
        let runtime = self.runtime.lock().unwrap();
        let st = state(app);
        let core = st.core.lock().unwrap();
        let mut snapshot = runtime.tray_snapshot(&core);
        let network = self.network.status();
        decorate(&runtime, &mut snapshot, &network, &core.settings.language);
        let context = runtime.tray_context(&core, &snapshot);
        let ready = runtime.tray_ready();
        let can_emergency_exit = runtime.tray_can_close_overlay(&context, || has_local_break_overlay(app));
        snapshot.tray = Some(TrayView {
            ready,
            can_act: runtime.tray_can_act(&network, self.network.session_id()),
            can_emergency_exit,
            source: context.source.clone(),
            context,
        });
        snapshot
    }

    pub fn cursor_authorized(&self) -> bool {
        let runtime = self.runtime.lock().unwrap();
        !runtime.active_client() || (runtime.live() && runtime.replica.as_ref().is_some_and(|u|
            u.snapshot.phase == "working" && (1..=5).contains(&u.snapshot.next_break_in)))
    }

    pub fn get_settings(&self, app: &AppHandle) -> Value {
        let runtime = self.runtime.lock().unwrap();
        let settings = state(app).core.lock().unwrap().settings.clone();
        json!({"settings": settings, "config_revision": if runtime.temporary.is_some() { None } else { runtime.config_revision() }})
    }

    pub fn export_backup(&self, app: &AppHandle) -> Result<String, String> {
        let runtime = self.runtime.lock().unwrap();
        let settings = state(app).core.lock().unwrap().settings.clone();
        let backup = self.backup_snapshot(&runtime, settings)?;
        drop(runtime);
        backup.to_json()
    }

    fn backup_snapshot(&self, runtime: &Runtime, settings: Settings) -> Result<Backup, String> {
        AssetKey::from_settings(&settings)?;
        let read = |key| self.read_backup_asset(runtime, &key);
        let background = settings.has_image.then(|| read(AssetKey::Background)).transpose()?;
        let css = (!settings.break_css.is_empty()).then(|| read(AssetKey::Css)).transpose()?;
        let sounds = settings
            .custom_sounds
            .iter()
            .map(|sound| {
                Ok(BackupSound {
                    id: sound.id.clone(),
                    name: sound.name.clone(),
                    data_url: read(AssetKey::Sound(sound.id.clone()))?,
                })
            })
            .collect::<Result<_, String>>()?;
        Ok(Backup {
            expanse_backup: BACKUP_VERSION,
            app_version: env!("CARGO_PKG_VERSION").into(),
            settings,
            background,
            sounds,
            css,
        })
    }

    fn read_backup_asset(&self, runtime: &Runtime, key: &AssetKey) -> Result<String, String> {
        const INVALID: &str =
            "A settings attachment is missing or invalid. The backup could not be exported.";
        let data = if runtime.role == "standalone" {
            setting_assets::read_asset(&self.dir, key).map_err(|_| INVALID)?.1
        } else {
            let expected = &runtime.config_assets().iter()
                .find(|entry| &entry.asset.key == key).ok_or(INVALID)?.asset;
            let dir = expected.cache_dir(&self.asset_root(&runtime.group_id)).map_err(|_| INVALID)?;
            let (actual, data) = setting_assets::read_asset(&dir, key).map_err(|_| INVALID)?;
            if &actual != expected {
                return Err(INVALID.into());
            }
            data
        };
        String::from_utf8(data).map_err(|_| INVALID.into())
    }

    pub fn restore_backup(&self, app: &AppHandle, backup: Backup) -> Result<Settings, String> {
        let mut runtime = self.runtime.lock().unwrap();
        if runtime.role != "standalone" {
            return Err("Switch to standalone mode to restore a local backup".into());
        }
        let st = state(app);
        let mut core = st.core.lock().unwrap();
        let desired = backup.settings.clone();
        let changes = setting_entries::changes(&core.settings, &desired);
        setting_assets::restore_backup_assets(&self.dir, &backup, || {
            self.save_edit(app, &mut runtime, &mut core, desired, changes, None)
        })?;
        let settings = core.settings.clone();
        drop(core);
        drop(runtime);
        self.publish(app, true);
        let _ = app.emit("sync-assets", ());
        super::refresh_local_settings(app);
        Ok(settings)
    }

    pub fn get_stats(&self, app: &AppHandle, scope: Option<&str>, tray: bool) -> StatsReport {
        let runtime = self.runtime.lock().unwrap();
        let st = state(app);
        let core = st.core.lock().unwrap();
        let stats = match scope {
            Some("local") => runtime
                .previous
                .as_ref()
                .map_or_else(|| core.stats.clone(), |p| p.stats.clone()),
            Some("offline") if runtime.temporary.is_some() => core.stats.clone(),
            Some("offline") if runtime.role != "standalone" => {
                Stats::load(&self.temporary_path(&runtime.group_id))
            }
            Some("shared") if runtime.temporary.is_some() || runtime.active_client() => {
                runtime.group.as_ref().map_or_else(|| runtime.history.stats.clone(), |g| g.stats.clone())
            }
            Some("shared") if runtime.group.is_none() => Stats::default(),
            _ if runtime.active_client() => runtime.history.stats.clone(),
            _ => core.stats.clone(),
        };
        let shared = scope == Some("shared") || (scope.is_none() && runtime.temporary.is_none()
            && (runtime.active_client() || runtime.group.is_some()));
        let tray = tray && scope.is_none();
        let report_day = if shared {
            runtime.group.as_ref().map(|g| group_day(&g.time_zone, engine::now_epoch()))
                .or_else(|| replica_report_day(&runtime.history, runtime.replica.as_ref()))
        } else {
            tray.then(crate::stats::today_key)
        };
        let (source, work_mins) = if !tray {
            (None, None)
        } else if runtime.active_client() {
            let history = &runtime.history;
            let source = (history.group_id == runtime.group_id && runtime.tray_ready())
                .then(|| runtime.tray_epoch_source(history.host_epoch));
            (source, history.work_mins.or(Some(core.settings.work_mins)))
        } else {
            (Some(runtime.tray_source()), Some(core.settings.work_mins))
        };
        StatsReport {
            stats,
            report_day,
            source,
            work_mins,
        }
    }

    pub fn save_stats(&self, app: &AppHandle) {
        let runtime = self.runtime.lock().unwrap();
        let st = state(app);
        let path = if runtime.temporary.is_some() {
            self.temporary_path(&runtime.group_id)
        } else if runtime.role == "standalone" {
            st.paths.stats.clone()
        } else {
            return;
        };
        st.core.lock().unwrap().stats.save(&path);
    }

    pub fn is_standalone(&self) -> bool {
        self.runtime.lock().unwrap().role == "standalone"
    }

    pub fn checkpoint(&self, app: &AppHandle) {
        let runtime = self.runtime.lock().unwrap();
        if let Some(group) = &runtime.group {
            let _saved = lan_state::write(
                &self.group_path(&group.group_id, "authority-v1.json"),
                group,
            );
            #[cfg(debug_assertions)]
            if let Err(error) = _saved {
                super::log_warn!("cannot checkpoint group: {error}");
            }
        }
        if runtime.role == "client" || runtime.temporary.is_some() {
            let st = state(app);
            let core = st.core.lock().unwrap();
            if runtime.temporary.is_some() {
                core.stats.save(&self.temporary_path(&runtime.group_id));
            }
            let _saved = self.save_client(&runtime, &core, runtime.temporary);
            #[cfg(debug_assertions)]
            if _saved.is_err() {
                let mut runtime = runtime;
                runtime.warn_state("checkpoint_save_failed", "progress_write");
            }
        }
    }

    pub fn sound_allowed(&self) -> bool {
        let runtime = self.runtime.lock().unwrap();
        if runtime.temporary.is_some() {
            true
        } else if runtime.active_client() {
            runtime.replica.as_ref().is_some_and(|u| u.peer_sound)
        } else {
            runtime.group.is_none() || runtime.sound_session.is_none()
        }
    }

    pub fn status(&self) -> Value {
        let status = self.network.status();
        let runtime = self.runtime.lock().unwrap();
        let manual = runtime.temporary == Some(OfflineMode::Manual);
        let connection = runtime.connection(&status);
        let view = runtime.sync_view(&status);
        let host_id = if status.role == "host" {
            Some(status.device_id.as_str())
        } else {
            status.members.first().map(|member| member.peer.device_id.as_str())
        };
        let interfaces = lan::interfaces().unwrap_or_default();
        let recommended_ip = if status.role == "standalone" {
            lan::recommended_interface(&interfaces)
        } else {
            None
        };
        let mut addresses = interfaces.iter().map(|interface| interface.ip().to_string()).collect::<Vec<_>>();
        addresses.dedup();
        json!({
            "role": status.role, "connection": connection, "device_name": status.device_name,
            "interfaces": addresses, "recommended_ip": recommended_ip,
            "host_ip": status.ip, "port": status.port, "default_port": lan::DEFAULT_PORT,
            "group_id": status.group_id, "connection_key": status.connection_key,
            "connection_key_expires_utc": status.connection_key_expires_utc, "needs_repair": status.needs_repair,
            "members": view.members, "device_id": status.device_id, "host_id": host_id, "devices": view.devices,
            "total_devices": view.total_devices, "max_devices": lan::MAX_DEVICES,
            "last_sync": if runtime.active_client() {
                runtime.received.map(|receipt| engine::now_epoch() - receipt.at.elapsed().as_secs() as i64)
            } else { status.last_sync }, "online": status.online,
            "participating": runtime.participating, "temporary_standalone": runtime.temporary.is_some(),
            "manual_temporary": manual,
            "can_return": manual && runtime.can_return(OfflineMode::Manual, self.network.session_id(), Instant::now()),
            "error": runtime.error.as_ref().or(status.error.as_ref()), "protocol_version": lan::PROTOCOL_VERSION,
            "sequence": runtime.group.as_ref().and_then(|g| g.events.back()).map(|e| e.sequence)
                .or_else(|| runtime.replica.as_ref().map(|u| u.sequence)),
            "cached": (runtime.replica.is_some() || !runtime.history.group_id.is_empty()) && !runtime.live(), "config_revision": runtime.config_revision(),
            "time_zone": runtime.group.as_ref().map(|g| g.time_zone.as_str())
                .or_else(|| (!runtime.history.time_zone.is_empty()).then_some(runtime.history.time_zone.as_str())),
            "coverage": if runtime.incomplete { "incomplete" } else { "complete" },
            "protection": runtime.activity.protection.map(Protection::label),
        })
    }

    pub fn control(&self, app: &AppHandle, request: Control) -> Result<Value, String> {
        if !cfg!(any(target_os = "macos", windows)) {
            return Err("LAN sync is available on macOS and Windows".into());
        }
        let had_saved_group = self.has_saved_group();
        if had_saved_group
            && matches!(&request, Control::Join { .. } | Control::PairCode | Control::Reconnect { .. })
        {
            self.ensure_role(app)?;
        }
        match request {
            Control::Host {
                device_name,
                ip,
                port,
            } => {
                let ip = match ip {
                    Some(ip) => ip,
                    None => lan::recommended_interface(&lan::interfaces()?)
                        .ok_or("No local network address is available. Connect to Wi-Fi or Ethernet, then try again.")?
                        .to_string(),
                };
                let name = device_name.unwrap_or_else(lan::default_device_name);
                self.network.host(name, ip, port.unwrap_or(lan::DEFAULT_PORT))?;
            }
            Control::Join { ip, connection_key, device_name } => self.network.pair_named(ip, connection_key, device_name)?,
            Control::PairCode => self.network.new_connection_key()?,
            Control::Revoke { device_id } => self.network.revoke(&device_id)?,
            Control::Reconnect { ip, port } => self.network.reconnect(ip, port)?,
            Control::Participate { participating } => {
                self.runtime.lock().unwrap().participating = participating
            }
            Control::Temporary => self.change_temporary(app, OfflineChange::Enter(OfflineMode::Manual))?,
            Control::Return => self.change_temporary(app, OfflineChange::Return(OfflineMode::Manual))?,
            Control::Leave { restore_previous } => {
                self.runtime.lock().unwrap().adopt_on_leave = !restore_previous;
                let result = self.network.leave();
                if self.network.status().role == "standalone" {
                    self.ensure_role(app)?;
                } else {
                    self.runtime.lock().unwrap().adopt_on_leave = false;
                }
                result?;
            }
        }
        if let Err(error) = self.ensure_role(app) {
            if !had_saved_group {
                let _ = self.network.leave();
            }
            return Err(error);
        }
        super::broadcast(app);
        Ok(self.status())
    }

    fn change_temporary(&self, app: &AppHandle, change: OfflineChange) -> Result<(), String> {
        let _presentation = self.presentation.lock().unwrap();
        let mut runtime = self.runtime.lock().unwrap();
        let now = Instant::now();
        let status = self.network.status();
        let host = runtime.role == "host";
        let (target, allowed) = match change {
            OfflineChange::Enter(OfflineMode::Disconnected) => {
                // A snapshot may have arrived between the ticker's check and the transition.
                if !runtime.should_fall_back(now) || (host && status.members.is_empty()) {
                    return Ok(());
                }
                (Some(OfflineMode::Disconnected), true)
            }
            OfflineChange::Enter(OfflineMode::Manual) => (
                Some(OfflineMode::Manual),
                runtime.active_client() && !(status.online && runtime.live()),
            ),
            OfflineChange::Return(mode) => (None, if host {
                mode == OfflineMode::Disconnected && runtime.can_host_return(&status, now)
            } else {
                runtime.can_return(mode, self.network.session_id(), now)
            }),
        };
        let enable = target.is_some();
        #[cfg(debug_assertions)]
        let failed_event = if enable { "fallback_failed" } else { "return_failed" };
        if !allowed {
            #[cfg(debug_assertions)]
            runtime.warn_state(failed_event, "mode_or_connection_changed");
            return Err(
                "This mode change is unavailable while the connection is in its current state"
                    .into(),
            );
        }
        let st = state(app);
        let mut core = st.core.lock().unwrap();
        let had_break = core.e.brk.is_some() || runtime.shown.is_some();
        let old_break = runtime.authority_break_id();
        let mut resumed_group = None;
        let mut next = if enable {
            let stats = Stats::load(&self.temporary_path(&runtime.group_id));
            if host {
                let snapshot = core.snapshot();
                let elapsed = runtime.last_authority_tick.map_or(Duration::ZERO, |t| now.saturating_duration_since(t));
                let mut offline = Core::new(core.settings.clone(), stats);
                offline.resume_offline(Some(&core.offline_cadence()), &snapshot,
                    chrono::Utc::now().timestamp_millis(), elapsed);
                if let Some(confirmed) = runtime.last_authority_tick {
                    offline.continue_observed_work(&snapshot, runtime.observed_work_since(confirmed));
                }
                offline
            } else {
                runtime.offline_core(core.settings.clone(), stats, now)
            }
        } else {
            let saved = lan_state::write(&self.temporary_path(&runtime.group_id), &core.stats);
            #[cfg(debug_assertions)]
            if saved.is_err() { runtime.warn_state(failed_event, "offline_history_write"); }
            saved.map_err(|error| format!("Cannot save offline history: {error}"))?;
            if let Some(group) = &runtime.group {
                let mut group = group.clone();
                let group_now = runtime.clock_now();
                let next = core.rejoin_as_host(group.time_zone.clone(), group_now, group.stats.clone());
                if !core.offline_break_is_inherited() || next.e.brk.is_none() {
                    if let Some(id) = group.break_id.take() {
                        group.event("break_interrupted", id);
                    }
                }
                if next.e.brk.is_some() && group.break_id.is_none() {
                    group.occurrence_seq += 1;
                    group.break_id = Some(group.occurrence_seq);
                    group.event("break_started", group.occurrence_seq);
                }
                group.cycle_id += 1;
                group.revision += 1;
                group.saved_at = engine::now_epoch();
                group.engine = next.e.clone();
                group.pause_remaining = next.e.pause.flatten()
                    .map(|deadline| deadline.saturating_sub(group_now).max(0) as u64);
                group.prebreak_visible = false;
                group.occurrences.retain(|o| o.expires_at > group.saved_at);
                lan_state::write(&self.group_path(&group.group_id, "authority-v1.json"), &group)
                    .map_err(|error| format!("Cannot save restored authority: {error}"))?;
                resumed_group = Some(group);
                next
            } else {
                Core::new(core.settings.clone(), Stats::default())
            }
        };
        let preserve_overlay = runtime.shown.filter(|(id, deadline)| *deadline > now
            && old_break == Some(*id)
            && (enable || resumed_group.as_ref().is_none_or(|group| group.break_id == Some(*id)))
            && if enable { next.offline_break_is_inherited() } else { core.offline_break_is_inherited() });
        let keep_overlay = preserve_overlay.or_else(|| {
            let group = resumed_group.as_ref()?;
            let id = group.break_id?;
            let remaining = next.e.brk.as_ref()?.remaining();
            (remaining > 0 && !core.offline_break_is_inherited() && !st.break_wins.lock().unwrap().list.is_empty())
                .then(|| (id, now + Duration::from_secs(remaining)))
        });
        let checkpoint = self.save_client(&runtime, &next, target);
        #[cfg(debug_assertions)]
        if checkpoint.is_err() { runtime.warn_state(failed_event, "checkpoint_write"); }
        let checkpoint_error = match checkpoint {
            Ok(()) => None,
            // A host has already persisted the returned authority with a newer cycle.
            Err(_) if resumed_group.is_some() => None,
            Err(error) if enable => Some(error),
            Err(error) => return Err(error),
        };
        if !enable && !host {
            if keep_overlay.is_none() {
                if let Some((id, _)) = runtime.shown {
                    runtime.dismissed_break = Some(id);
                }
            }
            if let Some(update) = &mut runtime.replica {
                localize_break_message(&mut update.snapshot, &next.settings);
            }
            next.e.brk = runtime.replica.as_ref().and_then(|u| u.snapshot.brk.clone());
        }
        *core = next;
        if let Some(group) = resumed_group {
            runtime.group = Some(group);
            runtime.last_authority_tick = Some(now);
            runtime.last_tick = Some(runtime.clock_now());
            runtime.clock = PresenceClock::new();
            runtime.incomplete = false;
            runtime.sound_session = None;
        }
        runtime.temporary = target;
        runtime.tray_source = Uuid::new_v4();
        runtime.error = checkpoint_error;
        runtime.shown = keep_overlay;
        runtime.observed_active.clear();
        #[cfg(debug_assertions)]
        {
            let (event, reason) = match change {
                OfflineChange::Enter(OfflineMode::Disconnected) => ("offline_fallback", "snapshot_timeout"),
                OfflineChange::Enter(OfflineMode::Manual) => ("offline_fallback", "user_request"),
                OfflineChange::Return(OfflineMode::Disconnected) => ("return_automatic", "accepted_authority"),
                OfflineChange::Return(OfflineMode::Manual) => ("return_confirmed", "user_request"),
            };
            if host {
                let reason = if enable { "peer_status_timeout" } else { "peer_status_reconciled" };
                let peer_age = runtime.last_peer_status.map_or(0, |t| now.saturating_duration_since(t).as_millis());
                let snap = core.snapshot();
                super::log_info!("lan state: {event} reason={reason} role=host elapsed_ms={peer_age} phase={} work_secs={} next_break_secs={}",
                    snap.phase, snap.work_secs, snap.next_break_in);
            } else {
                super::log_info!("{}", state_log_line(event, reason, runtime.snapshot_age(now), runtime.replica.as_ref()));
            }
            if enable {
                runtime.diagnostics.gap_open = true;
                if let Some((id, deadline)) = keep_overlay.filter(|(id, _)| runtime.dismissed_break != Some(*id)) {
                    runtime.diagnostics.inherited_overlay = Some((id, deadline));
                    super::log_info!("lan state: inherited_overlay_retained break_id={id} remaining_ms={}",
                        deadline.saturating_duration_since(now).as_millis());
                }
            } else {
                runtime.diagnostics.gap_open = false;
                if keep_overlay.is_none() {
                    runtime.finish_overlay_log("return_to_group");
                }
            }
        }
        runtime.prebreak = false;
        drop(core);
        drop(runtime);
        if keep_overlay.is_none() {
            if had_break {
                super::media::resume_paused();
            }
            super::end_break_windows(app, 0);
        }
        super::close_heads_up(app);
        let _ = app.emit("sync-reminders", Vec::<u64>::new());
        super::refresh_local_settings(app);
        drop(_presentation);
        if !enable {
            if host {
                self.publish(app, true);
            }
            self.present(app, Vec::new());
        }
        let _ = app.emit("sync-status", ());
        Ok(())
    }

    pub fn emergency_exit(
        &self,
        app: &AppHandle,
        break_id: Option<u64>,
        tray_context: Option<&TrayActionContext>,
    ) -> Result<EmergencyExitReceipt, String> {
        self.break_window_action(app, break_id, lan::BreakScreenAction::CloseOverlay, tray_context)
    }

    pub fn lock_break_screens(&self, app: &AppHandle, break_id: Option<u64>) -> Result<(), String> {
        self.break_window_action(app, break_id, lan::BreakScreenAction::LockScreen, None)
            .map(|_| ())
    }

    fn break_window_action(
        &self,
        app: &AppHandle,
        break_id: Option<u64>,
        action: lan::BreakScreenAction,
        tray_context: Option<&TrayActionContext>,
    ) -> Result<EmergencyExitReceipt, String> {
        let _presentation = self.presentation.lock().unwrap();
        let status = self.network.status();
        let mut runtime = self.runtime.lock().unwrap();
        let mut command = None;
        let mut recipients = Vec::new();
        let peer_unconfirmed = break_id.is_some() && runtime.role != "standalone";
        if let Some(context) = tray_context {
            let st = state(app);
            let core = st.core.lock().unwrap();
            let snapshot = runtime.tray_snapshot(&core);
            let current = runtime.tray_context(&core, &snapshot);
            if break_id != context.break_id || !current.matches_break(context)
                || !runtime.tray_can_close_overlay(&current, || has_local_break_overlay(app))
            {
                return Err("State updated".into());
            }
        }
        if runtime.role == "standalone" || runtime.temporary.is_some() {
            let st = state(app);
            let core = st.core.lock().unwrap();
            let active = core.e.brk.is_some();
            let inherited = core.offline_break_is_inherited() && runtime.shown.map(|(id, _)| id) == break_id;
            if (action == lan::BreakScreenAction::LockScreen && !active)
                || (active && break_id.is_some() && !inherited)
            {
                return Err("No break is open".into());
            }
            if inherited && action == lan::BreakScreenAction::CloseOverlay {
                #[cfg(debug_assertions)]
                runtime.finish_overlay_log("emergency_dismiss");
                runtime.dismissed_break = break_id;
                runtime.shown = None;
            }
        } else {
            let current = runtime.break_control(action);
            let shown = runtime.shown.map(|(id, _)| id);
            let actual = current.as_ref().map(|c| c.break_id).or(shown);
            if (actual.is_none() && action == lan::BreakScreenAction::LockScreen)
                || (actual.is_some() && break_id.is_some_and(|id| Some(id) != actual))
            {
                return Err("State updated".into());
            }
            if action == lan::BreakScreenAction::CloseOverlay {
                runtime.dismissed_break = actual;
                runtime.shown = None;
            }
            // The UI stays usable when offline. An unconfirmed/stale local break
            // can be dismissed, but it cannot request any remote side effect.
            if break_id == actual && !runtime.host_gap(&status, Instant::now()) {
                command = current;
                recipients.extend(status.members.iter().filter_map(|member| member.session)
                    .filter(|&id| runtime.can_notify_break_peer(id, tray_context)));
            }
        }
        drop(runtime);
        // Queue the authenticated peer's request before locking this OS session.
        // No network round trip is needed for either local escape or local lock.
        let mut delivery = Ok(());
        if let Some(command) = command {
            for session in recipients {
                delivery = delivery.and(self.network.send_break_screen(session, command.clone()));
            }
        }
        Self::apply_screen_control(app, action);
        if tray_context.is_some() && action == lan::BreakScreenAction::CloseOverlay {
            // Local closure is complete even when the peer transport failed.
            // A queued peer command cannot confirm that its overlay closed.
            return Ok(EmergencyExitReceipt { peer_unconfirmed });
        }
        delivery.map(|_| EmergencyExitReceipt { peer_unconfirmed })
    }

    fn apply_screen_control(app: &AppHandle, action: lan::BreakScreenAction) {
        match action {
            lan::BreakScreenAction::LockScreen => platform::lock_break_screen(),
            lan::BreakScreenAction::CloseOverlay => {
                super::media::resume_paused();
                super::end_break_windows(app, 0);
            }
        }
    }

    fn receive_screen_control(
        &self,
        app: &AppHandle,
        session: uuid::Uuid,
        received: Instant,
        command: lan::BreakScreenControl,
    ) {
        let _presentation = self.presentation.lock().unwrap();
        if received.elapsed() >= STALE || self.network.session_peer(session).is_none() {
            return;
        }
        let mut runtime = self.runtime.lock().unwrap();
        if runtime.role == "host" {
            let status = self.network.status();
            if !runtime.matches_screen_control(&command)
                || runtime.fresh_client(Some(session), Instant::now(), MISSED_DEVICE_STATUS).is_none()
            {
                return;
            }
            for target in status.members.iter().filter_map(|member| member.session) {
                if target != session && runtime.fresh_client(Some(target), Instant::now(), MISSED_DEVICE_STATUS).is_some() {
                    let _ = self.network.send_break_screen(target, command.clone());
                }
            }
        }
        if !runtime.accepts_screen_control(&command)
            || (runtime.active_client() && !runtime.can_notify_break_peer(session, None))
        {
            return;
        }
        match command.action {
            lan::BreakScreenAction::LockScreen => {
                // Observe actual OS state at execution. An old activity heartbeat
                // must not put an already locked/sleeping Mac back into the lock flow.
                if !matches!(platform::sync_screen_state(), Some((false, false))) {
                    return;
                }
            }
            lan::BreakScreenAction::CloseOverlay => {
                runtime.dismissed_break = Some(command.break_id);
                runtime.shown = None;
            }
        }
        drop(runtime);
        Self::apply_screen_control(app, command.action);
    }

    pub fn active_reminder_ids(&self) -> Vec<u64> {
        let runtime = self.runtime.lock().unwrap();
        if runtime.temporary.is_some() || runtime.role == "standalone"
            || (runtime.active_client() && !runtime.live())
            || runtime.host_gap(&self.network.status(), Instant::now()) {
            return Vec::new();
        }
        let (break_id, occurrences) = if let Some(g) = &runtime.group {
            (g.break_id, &g.occurrences)
        } else if let Some(u) = &runtime.replica {
            (u.snapshot.break_id, &u.occurrences)
        } else {
            return Vec::new();
        };
        if break_id.is_some() {
            return Vec::new();
        }
        occurrences.iter().map(|o| o.id).collect()
    }

    pub fn persist_private_settings(&self, app: &AppHandle) -> Result<(), String> {
        let mut runtime = self.runtime.lock().unwrap();
        let st = state(app);
        let settings = st.core.lock().unwrap().settings.clone();
        let before = Settings::load(&st.paths.settings);
        let mut config = runtime.local_config.clone();
        config.versions.record(&before, &settings, chrono::Utc::now().timestamp_millis(), &self.network.status().device_id)?;
        self.store_settings(app, &settings, &config)?;
        runtime.local_config = config;
        Ok(())
    }

    pub fn timer_action(
        &self,
        app: &AppHandle,
        name: &str,
        arg: Option<i64>,
        break_id: Option<u64>,
        occurrence_id: Option<u64>,
        wait: bool,
        tray_context: Option<&TrayActionContext>,
    ) -> Option<Result<Option<TrayActionContext>, String>> {
        if !super::is_timer_action(name) {
            return None;
        }
        let extending = name == "extend_break_countdown";
        let presentation = self.presentation.lock().unwrap();
        let mut runtime = self.runtime.lock().unwrap();
        let st = state(app);
        let mut core = st.core.lock().unwrap();
        let tray_session = if let Some(context) = tray_context {
            if runtime.tray_context(&core, &runtime.tray_snapshot(&core)) != *context {
                return Some(Err("State updated".into()));
            }
            if !runtime.tray_can_act(&self.network.status(), self.network.session_id()) {
                return Some(Err("The host is unavailable".into()));
            }
            context.session
        } else {
            None
        };
        let standalone = runtime.role == "standalone";
        if standalone || runtime.temporary.is_some() {
            if standalone && (break_id.is_some() || occurrence_id.is_some()) {
                return Some(Err("State updated".into()));
            }
            if standalone && tray_context.is_none() && !extending {
                return None;
            }
            if !standalone && !runtime.accepts_offline_action(&core, break_id, occurrence_id) {
                return Some(Err("State updated".into()));
            }
            let validation = if tray_context.is_some() {
                validate_tray_action(&core, name, arg)
            } else if extending {
                validate_extend(&core, arg)
            } else {
                Ok(())
            };
            if let Err(error) = validation {
                return Some(Err(error.into()));
            }
            let inherited = core.offline_break_is_inherited();
            let before = extending.then(|| core.e.clone());
            let effects = super::timer_action_on(&mut core, name, arg);
            if let Some(before) = before {
                let saved = if standalone {
                    core.saved_state().try_save(&st.paths.state).map_err(|error| error.to_string())
                } else {
                    self.save_client(&runtime, &core, runtime.temporary)
                };
                if let Err(error) = saved {
                    core.e = before;
                    return Some(Err(format!("Cannot save timer state: {error}")));
                }
            }
            if inherited && !core.offline_break_is_inherited() {
                #[cfg(debug_assertions)]
                runtime.finish_overlay_log("local_end");
                runtime.dismissed_break = runtime.shown.take().map(|(id, _)| id);
            }
            let receipt = tray_context.map(|_| runtime.tray_context(&core, &runtime.tray_snapshot(&core)));
            drop(core);
            drop(runtime);
            apply(app, effects);
            return Some(Ok(receipt));
        }
        drop(core);
        drop(presentation);
        if runtime.host_gap(&self.network.status(), Instant::now()) {
            return Some(Err("The host is unavailable".into()));
        }
        let (host_epoch, cycle_id, observed_break) = if let Some(g) = &runtime.group {
            (g.host_epoch, g.cycle_id, g.break_id)
        } else if let Some(u) = runtime.replica.as_ref().filter(|_| runtime.live()) {
            (u.host_epoch, u.cycle_id, u.snapshot.break_id)
        } else {
            return Some(Err("The host is unavailable".into()));
        };
        let request = ActionRequest {
            request_id: runtime.request_id(),
            host_epoch,
            cycle_id,
            name: name.into(),
            arg,
            break_id: break_id.or(observed_break),
            occurrence_id,
            tray_target: tray_context.map(|context| context.target.clone()),
        };
        let result = if runtime.group.is_some() {
            let reply = self.handle_action(app, runtime, request, None);
            reply.error.map_or(Ok(reply.tray_receipt), Err)
        } else {
            let Some(session) = tray_session.or_else(|| runtime.received.map(|receipt| receipt.session)) else {
                return Some(Err("The host is unavailable".into()));
            };
            self.send_request(runtime, "ACTION_REQUEST", &request.request_id, &request, wait, session)
        };
        Some(result.and_then(|receipt| {
            let Some(original) = tray_context else { return Ok(None) };
            if self.runtime.lock().unwrap().tray_source() != original.source {
                return Err("State updated".into());
            }
            Ok(Some(match receipt {
                Some(confirmed) => TrayActionContext {
                    source: original.source.clone(),
                    session: original.session,
                    epoch: confirmed.epoch,
                    cycle_id: confirmed.cycle_id,
                    break_id: confirmed.break_id,
                    target: confirmed.target,
                },
                None => original.clone(),
            }))
        }))
    }

    fn send_request(
        &self,
        mut runtime: std::sync::MutexGuard<'_, Runtime>,
        kind: &str,
        id: &str,
        request: &impl Serialize,
        wait: bool,
        session: Uuid,
    ) -> Result<Option<TrayActionReceipt>, String> {
        let payload = serde_json::to_value(request).map_err(|error| error.to_string())?;
        let receiver = wait.then(|| {
            let (sender, receiver) = mpsc::sync_channel(1);
            runtime.pending.insert(id.into(), PendingReply { session, sender });
            receiver
        });
        // An action or settings batch belongs to the same authenticated connection
        // as its source state. A replacement session will negotiate and retry separately.
        let sent = self.network.send_for_session(session, kind, payload);
        drop(runtime);
        let result = sent.and_then(|_| {
            let Some(receiver) = receiver else { return Ok(None) };
            let reply = receiver.recv_timeout(Duration::from_secs(3)).map_err(|error| {
                match error {
                    mpsc::RecvTimeoutError::Disconnected => "State updated".to_string(),
                    mpsc::RecvTimeoutError::Timeout => "Host confirmation timed out".to_string(),
                }
            })?;
            if self.network.session_id() != Some(session) {
                return Err("State updated".into());
            }
            reply.error.map_or(Ok(reply.tray_receipt), Err)
        });
        self.runtime.lock().unwrap().pending.remove(id);
        result
    }

    fn handle_action(
        &self,
        app: &AppHandle,
        mut runtime: std::sync::MutexGuard<'_, Runtime>,
        request: ActionRequest,
        peer: Option<SnapshotReceipt>,
    ) -> ActionResult {
        let result = |error| ActionResult {
            request_id: request.request_id.clone(),
            error,
            tray_receipt: None,
        };
        let status = self.network.status();
        if runtime.role != "host" || runtime.temporary.is_some()
            || runtime.host_gap(&status, Instant::now())
        {
            return result(Some("The host is unavailable".into()));
        }
        let device_id = match peer {
            Some(receipt) if receipt.at.elapsed() < STALE => self.network.session_peer(receipt.session),
            Some(_) => None,
            None => Some(status.device_id),
        };
        let Some(device_id) = device_id else {
            return result(Some("State updated".into()));
        };
        let Some(mut group) = runtime.group.take() else {
            return result(Some("The host is unavailable".into()));
        };
        if request.host_epoch == group.host_epoch {
            if let Some(previous) = group.action_result(&device_id, &request.request_id) {
                runtime.group = Some(group);
                return previous;
            }
        }
        let st = state(app);
        let mut core = st.core.lock().unwrap();
        if let Err(error) = validate_action(&group, &core, &request) {
            runtime.group = Some(group);
            return result(Some(error.into()));
        }
        let before = group.clone();
        core.group_now = Some(runtime.clock_now());
        let mut effects = if matches!(request.name.as_str(), "reminder_done" | "reminder_dismiss") {
            let id = request.occurrence_id.unwrap_or_default();
            group.occurrences.retain(|o| o.id != id);
            if request.name == "reminder_done" {
                core.reminder_done();
            }
            group.event(&request.name, id);
            Vec::new()
        } else {
            super::timer_action_on(&mut core, &request.name, request.arg)
        };
        let mut reply = result(None);
        let action = Some((device_id.as_str(), &mut reply, request.tray_target.is_some()));
        let saved = self.advance(&mut runtime, &mut group, &mut core, &mut effects, action);
        if saved.is_err() {
            core.e = before.engine.clone();
            core.stats = before.stats.clone();
            group = before;
        } else {
            runtime.last_authority_tick = Some(Instant::now());
        }
        runtime.group = Some(group);
        drop(core);
        drop(runtime);
        if let Err(error) = saved {
            return result(Some(error));
        }
        self.publish(app, true);
        self.present(app, effects);
        reply
    }

    pub fn save_settings(
        &self,
        app: &AppHandle,
        settings: Settings,
        base: Option<Settings>,
        expected: Option<u64>,
    ) -> Result<Option<u64>, String> {
        let st = state(app);
        let mut runtime = self.runtime.lock().unwrap();
        let mut core = st.core.lock().unwrap();
        if base.is_none() && runtime.role != "standalone"
            && runtime.temporary.is_none() && expected != runtime.config_revision()
        {
            return Err("Shared settings changed. Reload and try again.".into());
        }
        let base = base.as_ref().unwrap_or(&core.settings);
        let mut desired = if runtime.role == "standalone" {
            settings.clone()
        } else {
            core.settings.clone()
        };
        if runtime.role == "standalone" {
            desired.wellness.custom.truncate(5);
        } else {
            apply_local_setting_changes(&mut desired, base, &settings);
        }
        let mut changes = setting_entries::changes(base, &settings);
        if runtime.role != "standalone" {
            // CSS changes in a group must travel with the stylesheet digest, via edit_asset.
            changes.remove(CSS_SETTING_KEY);
        }
        self.save_edit(app, &mut runtime, &mut core, desired, changes, None)?;
        let revision = runtime.config_revision();
        drop(core);
        drop(runtime);
        self.publish(app, true);
        super::refresh_local_settings(app);
        Ok(revision)
    }

    fn store_settings(
        &self, app: &AppHandle, settings: &Settings, config: &LocalConfig,
    ) -> Result<(), String> {
        let staged = SettingsFile { settings, config };
        lan_state::write(&state(app).paths.settings, &staged)
            .map_err(|error| format!("Cannot save settings: {error}"))
    }

    fn save_edit(
        &self,
        app: &AppHandle,
        runtime: &mut Runtime,
        core: &mut Core,
        mut desired: Settings,
        mut changes: BTreeMap<String, Value>,
        asset: Option<AssetEdit>,
    ) -> Result<(), String> {
        let writer = self.network.status().device_id;
        let now = chrono::Utc::now().timestamp_millis();
        let mut config = runtime.local_config.clone();
        let mut host = runtime.group.clone();
        if let Some(group) = &mut config.group {
            if let Some(asset) = &asset {
                // Replacing an attachment can keep exactly the same display name.
                changes.entry(asset.setting_key()).or_insert_with(|| asset.setting_value(&desired));
            }
            let draft = group.entries.version_changes(changes, now, &writer)?;
            group.entries.merge_versioned(&draft)?;
            group.entries.apply_to(&mut desired)?;
            if let Some(asset) = &asset {
                group.set_asset(asset, group.entries.version(&asset.setting_key()).unwrap());
            }
            if let Some(authority) = &mut host {
                if !draft.is_empty() {
                    Self::advance_config(authority, group, &desired)?;
                }
            } else {
                group.pending.extend_newer(&draft)?;
                if let Some(asset) = asset {
                    group.pending_assets.retain(|previous| previous.key != asset.key);
                    group.pending_assets.push(asset);
                }
                // Capture edits made after a ready message, before the modes switch.
                if !draft.is_empty() {
                    runtime.config_session.ready_revision = None;
                }
            }
        }
        config.versions.record(&core.settings, &desired, now, &writer)?;
        if let Some(group) = &config.group {
            config.versions.adopt_shared(&group.entries);
        }
        self.store_settings(app, &desired, &config)?;
        #[cfg(debug_assertions)]
        super::log_info!(
            "lan settings: local_saved role={} offline={} pending={} work_version={}",
            runtime.role, runtime.temporary.is_some(),
            config.group.as_ref().map_or(0, |group| group.pending.len()),
            config.group.as_ref().and_then(|group| group.entries.version("work_mins"))
                .map_or(0, |version| version.revision),
        );
        core.settings = desired;
        runtime.local_config = config;
        runtime.group = host;
        Ok(())
    }

    fn advance_config(
        authority: &mut Authority, group: &GroupSettings, settings: &Settings,
    ) -> Result<(), String> {
        authority.config_revision = authority.config_revision.checked_add(1)
            .ok_or("Settings revision exhausted")?;
        authority.revision += 1;
        authority.setting_entries = group.entries.clone();
        authority.setting_assets = Some(group.assets.clone());
        authority.config = SharedConfig::from_settings(settings);
        if !settings.prebreak_enabled {
            authority.prebreak_visible = false;
        }
        lan::validate_config_frame(json!(ConfigSnapshot::from(&*authority)))
    }

    pub fn edit_asset(
        &self,
        app: &AppHandle,
        key: AssetKey,
        data: Option<&str>,
        edit: impl FnOnce(&mut Settings),
    ) -> Option<Result<(), String>> {
        let mut runtime = self.runtime.lock().unwrap();
        if runtime.role == "standalone" {
            return None;
        }
        Some((|| {
            let content = data.map(|text| {
                let asset = AssetRef::from_content(key.clone(), text.as_bytes())?;
                asset.write_content(&asset.cache_dir(&self.asset_root(&runtime.group_id))?, text.as_bytes())?;
                Ok::<_, String>(asset)
            }).transpose()?;
            let st = state(app);
            let mut core = st.core.lock().unwrap();
            let mut desired = core.settings.clone();
            edit(&mut desired);
            let changes = setting_entries::changes(&core.settings, &desired);
            self.save_edit(app, &mut runtime, &mut core, desired, changes, Some(AssetEdit { key, content }))?;
            drop(core);
            drop(runtime);
            self.publish(app, true);
            let _ = app.emit("sync-assets", ());
            let _ = app.emit("sync-config", ());
            super::refresh_local_settings(app);
            Ok(())
        })())
    }

    fn handle_config(&self, app: &AppHandle, session: Uuid, update: ConfigUpdate) -> ActionResult {
        let result = |error| ActionResult {
            request_id: update.request_id.clone(),
            error,
            tray_receipt: None,
        };
        let applied = (|| {
            let mut runtime = self.runtime.lock().unwrap();
            let mut next = runtime.group.clone().ok_or("The host is unavailable")?;
            let device_id = self.network.session_peer(session).ok_or("No paired client")?;
            if update.request_id.is_empty() || update.request_id.len() > 128
                || update.group_id != next.group_id || update.host_epoch != next.host_epoch
                || !update.changes.written_by(&device_id)
                || serde_json::to_vec(&update.changes).map_or(true, |bytes| bytes.len() > 96 * 1024)
            {
                return Err("Invalid shared settings request".into());
            }
            let mut config = runtime.local_config.clone();
            let group = config.group.as_mut().ok_or("Shared settings are unavailable")?;
            let st = state(app);
            let mut core = st.core.lock().unwrap();
            let asset_version = update.asset.as_ref().and_then(|asset| {
                group.entries.winning_version(&update.changes, &asset.setting_key())
            });
            let uploaded = update.asset.as_ref().and_then(|edit| edit.content.as_ref()).and_then(|asset| {
                let client = runtime.clients.get_mut(&session)?;
                if client.upload.as_ref().is_some_and(|transfer| transfer.asset == *asset) {
                    client.upload.take()
                } else {
                    None
                }
            });
            let changed = group.entries.merge_versioned(&update.changes)?;
            if !changed {
                return Ok(false);
            }
            let mut settings = core.settings.clone();
            group.entries.apply_to(&mut settings)?;
            if let Some((edit, version)) = update.asset.as_ref().zip(asset_version) {
                let keys = AssetKey::from_settings(&settings)?;
                if keys.contains(&edit.key) != edit.content.is_some() {
                    return Err("The shared setting does not match its asset".into());
                }
                if let Some(asset) = &edit.content {
                    if asset.key != edit.key {
                        return Err("Invalid shared setting asset".into());
                    }
                    let dir = asset.cache_dir(&self.asset_root(&next.group_id))?;
                    if !asset.matches_file(&dir)? {
                        let upload = uploaded.ok_or("The shared setting asset was not uploaded")?;
                        upload.assembly.install(&dir)?;
                    }
                }
                group.set_asset(edit, version);
            }
            Self::advance_config(&mut next, group, &settings)?;
            config.versions.adopt_shared(&group.entries);
            self.store_settings(app, &settings, &config)?;
            #[cfg(debug_assertions)]
            super::log_info!(
                "lan settings: host_merge applied=true submitted={} config_revision={} offline={}",
                update.changes.len(), next.config_revision, runtime.temporary.is_some(),
            );
            core.settings = settings;
            runtime.local_config = config;
            runtime.group = Some(next);
            Ok(true)
        })();
        match applied {
            Ok(true) => {
                // Normal publication reaches all online members. During fallback,
                // pump_config negotiates the new revision on each live session.
                self.publish(app, true);
                super::refresh_local_settings(app);
                let _ = app.emit("sync-config", ());
                let _ = app.emit("sync-assets", ());
                result(None)
            }
            outcome => {
                // A duplicate or a losing edit needs to reconcile only the sender.
                let runtime = self.runtime.lock().unwrap();
                if let Some(group) = &runtime.group {
                    let _ = self.network.send_for_session(session, "CONFIG_UPDATE", json!(ConfigSnapshot::from(group)));
                }
                if let Err(_error) = &outcome {
                    #[cfg(debug_assertions)]
                    super::log_warn!("lan settings: host_merge applied=false reason={_error}");
                }
                result(outcome.err())
            }
        }
    }

    fn pump_config(&self, app: &AppHandle) {
        let mut runtime = self.runtime.lock().unwrap();
        if let Some(authority) = &runtime.group {
            let revision = authority.config_revision;
            let sessions: Vec<_> = self.network.status().members.iter().filter_map(|m| m.session)
                .filter(|id| runtime.clients.get(id).is_none_or(|client| client.sent_config != Some(revision)))
                .collect();
            if !sessions.is_empty() {
                let snapshot = json!(ConfigSnapshot::from(authority));
                for session in sessions {
                    if self.network.send_for_session(session, "CONFIG_UPDATE", snapshot.clone()).is_ok() {
                        runtime.clients.entry(session).or_default().sent_config = Some(revision);
                    }
                }
            }
            return;
        }
        let Some(session) = self.network.session_id() else { return };
        runtime.begin_config_session(session);
        if runtime.role != "client" || !runtime.config_session.received || runtime.config_session.sending
            || runtime.config_session.retry_at.is_some_and(|at| Instant::now() < at)
        {
            return;
        }
        let (Some(epoch), Some(revision), Some(group)) = (
            runtime.config_epoch(), runtime.config_revision(), runtime.local_config.group.as_ref(),
        ) else { return };
        if group.pending.is_empty() {
            if runtime.missing_assets.is_empty() && runtime.download.is_none()
                && runtime.config_session.ready_revision != Some(revision)
                && self.network.send_for_session(session, "CONFIG_READY", json!({"epoch": epoch, "revision": revision})).is_ok()
            {
                runtime.config_session.ready_revision = Some(revision);
                #[cfg(debug_assertions)]
                super::log_info!("lan settings: peer_reconciled role=client config_revision={revision}");
            }
            return;
        }
        let asset = group.pending_assets.first().cloned();
        let mut changes = group.pending.clone();
        if let Some(edit) = &asset {
            let key = edit.setting_key();
            changes.retain(|name| name == key);
        }
        let update = ConfigUpdate {
            group_id: runtime.group_id.clone(), host_epoch: epoch, request_id: runtime.request_id(),
            changes, asset,
        };
        runtime.config_session.sending = true;
        drop(runtime);
        let app = app.clone();
        std::thread::spawn(move || {
            let sync = &state(&app).lan;
            let result = sync.flush_config(session, &update);
            let mut runtime = sync.runtime.lock().unwrap();
            if runtime.config_session.session == Some(session) {
                runtime.config_session.sending = false;
                runtime.config_session.retry_at = result.is_err().then(|| Instant::now() + Duration::from_secs(2));
            }
            #[cfg(debug_assertions)]
            match result {
                Ok(()) => super::log_info!("lan settings: pending_sent entries={} attachment={}",
                    update.changes.len(), update.asset.is_some()),
                Err(error) => super::log_warn!("lan settings: pending_retry reason={error}"),
            }
        });
    }

    fn flush_config(&self, session: Uuid, update: &ConfigUpdate) -> Result<(), String> {
        if let Some(asset) = update.asset.as_ref().and_then(|edit| edit.content.as_ref()) {
            let dir = asset.cache_dir(&self.asset_root(&update.group_id))?;
            for index in 0..asset.chunk_count() {
                let chunk = asset.read_chunk(&dir, index)?;
                let runtime = self.runtime.lock().unwrap();
                if self.network.session_id() != Some(session) || runtime.config_epoch() != Some(update.host_epoch) {
                    return Err("LAN session changed".into());
                }
                let upload = AssetUpload {
                    group_id: update.group_id.clone(), host_epoch: update.host_epoch,
                    request_id: runtime.request_id(), chunk,
                };
                self.send_request(runtime, "ASSET_UPLOAD", &upload.request_id, &upload, true, session)?;
            }
        }
        let runtime = self.runtime.lock().unwrap();
        if self.network.session_id() != Some(session) || runtime.config_epoch() != Some(update.host_epoch) {
            return Err("LAN session changed".into());
        }
        self.send_request(runtime, "CONFIG_UPDATE", &update.request_id, update, true, session).map(|_| ())
    }

    fn accept_config_snapshot(
        &self, app: &AppHandle, update: ConfigSnapshot, receipt: SnapshotReceipt,
    ) -> Result<(), String> {
        let mut runtime = self.runtime.lock().unwrap();
        if self.network.session_id() != Some(receipt.session) {
            return Err("State updated".into());
        }
        if update.group_id != runtime.group_id || update.entries.is_empty()
            || update.assets.iter().any(|entry| entry.asset.cache_dir(&self.asset_root(&update.group_id)).is_err())
            || runtime.shared_config.as_ref().is_some_and(|cached| {
                (cached.host_epoch, cached.revision) > (update.host_epoch, update.revision)
            })
        {
            return Err("Invalid authoritative setting snapshot".into());
        }
        runtime.begin_config_session(receipt.session);
        let mut config = runtime.local_config.clone();
        let group = config.group.as_mut().ok_or("Shared settings are unavailable")?;
        let pending_before = group.pending.len();
        group.reconcile(&update)?;
        let st = state(app);
        let mut core = st.core.lock().unwrap();
        let mut settings = core.settings.clone();
        group.entries.apply_to(&mut settings)?;
        let newer = runtime.shared_config.as_ref().is_none_or(|previous| {
            (previous.host_epoch, previous.revision) < (update.host_epoch, update.revision)
        });
        let pending_changed = pending_before != group.pending.len();
        // An identical frame is useful as a session acknowledgement, but needs no disk write.
        let changed = newer || !runtime.config_session.received || pending_changed;
        if changed {
            config.versions.adopt_shared(&group.entries);
            self.store_settings(app, &settings, &config)?;
            #[cfg(debug_assertions)]
            super::log_info!(
                "lan settings: snapshot_applied config_revision={} pending_before={} pending_after={} offline={}",
                update.revision, pending_before,
                config.group.as_ref().map_or(0, |group| group.pending.len()), runtime.temporary.is_some(),
            );
            core.settings = settings;
            runtime.local_config = config;
        }
        runtime.shared_config = Some(update);
        runtime.config_session.received = true;
        if changed {
            self.queue_assets(&mut runtime);
        }
        drop(core);
        drop(runtime);
        if changed {
            super::refresh_local_settings(app);
            let _ = app.emit("sync-config", ());
            let _ = app.emit("sync-assets", ());
        }
        Ok(())
    }

    fn request_video_activity(&self, runtime: &mut Runtime, status: &lan::LanStatus, enabled: bool, now: Instant) {
        for session in status.members.iter().filter_map(|member| member.session) {
            let client = runtime.clients.entry(session).or_default();
            // After the preference is turned off, already active clients can
            // still report the remaining idle grace from their last playback.
            if !enabled && !client.video_activity.is_some_and(|(_, until)| now < until) {
                continue;
            }
            if client.video_request.is_some_and(|(_, sent)| now.saturating_duration_since(sent) < MISSED_DEVICE_STATUS) {
                continue;
            }
            let request = VideoActivityRequest { id: Uuid::new_v4(), enabled };
            let sent = Instant::now();
            if self.network.send_for_session(session, "VIDEO_ACTIVITY_REQUEST", json!(request)).is_ok() {
                client.video_request = Some((request.id, sent));
            }
        }
    }

    fn reply_video_activity(&self, app: &AppHandle, request: VideoActivityRequest, session: Uuid) {
        #[cfg(not(target_os = "macos"))]
        let valid_ms = { let _ = app; 0 };
        #[cfg(target_os = "macos")]
        let valid_ms = {
            let runtime = self.runtime.lock().unwrap();
            if runtime.active_client() && runtime.participating
                && self.network.session_id() == Some(session)
                && platform::sync_screen_state() == Some((false, false))
            {
                let st = state(app);
                let enabled = request.enabled && st.core.lock().unwrap().settings.video_playback_presence;
                st.video_presence.lan_activity(enabled, platform::observed_idle_secs())
                    .map_or(0, |until| {
                        until.saturating_duration_since(Instant::now()).min(MISSED_DEVICE_STATUS).as_millis() as u64
                    })
            } else {
                0
            }
        };
        let reply = VideoActivityReply { request: request.id, valid_ms };
        let _ = self.network.send_for_session(session, "VIDEO_ACTIVITY_REPLY", json!(reply));
    }

    pub fn tick(&self, app: &AppHandle, input: Option<u64>, protection: Option<Protection>, frame: u64) -> bool {
        let mut runtime = self.runtime.lock().unwrap();
        if runtime.role == "standalone" {
            return false;
        }
        let now = Instant::now();
        let status = self.network.status();
        if runtime.role == "host" {
            if !status.members.is_empty() {
                runtime.last_peer_status.get_or_insert(now);
            } else {
                runtime.last_peer_status = None;
            }
        }
        let screen = runtime.participating.then(platform::sync_screen_state).flatten();
        let st = state(app);
        let video_enabled = st.core.lock().unwrap().settings.video_playback_presence;
        #[cfg(target_os = "macos")]
        let video_active = if runtime.role == "host" && runtime.temporary.is_none() && screen == Some((false, false)) {
            st.video_presence.lan_activity(video_enabled, input).is_some()
        } else {
            st.video_presence.set_enabled(video_enabled);
            false
        };
        #[cfg(not(target_os = "macos"))]
        let video_active = false;
        runtime.sample_local_activity(screen, input, video_active, protection, now);
        #[cfg(debug_assertions)]
        if runtime.diagnostics.inherited_overlay.is_some_and(|(_, deadline)| now >= deadline) {
            runtime.finish_overlay_log("known_deadline");
        }
        #[cfg(debug_assertions)]
        if runtime.snapshot_age(now) >= MISSED_SNAPSHOT {
            runtime.observe_gap("snapshot_gap", now);
        }
        if runtime.should_fall_back(now) {
            drop(runtime);
            if let Err(error) = self.change_temporary(app, OfflineChange::Enter(OfflineMode::Disconnected)) {
                self.runtime.lock().unwrap().error = Some(error);
            }
            // The six-second boundary has already been applied to the imported
            // cadence. Start counting local observations on the next tick.
            super::broadcast(app);
            return true;
        }
        if runtime.temporary == Some(OfflineMode::Disconnected)
            && (runtime.can_host_return(&status, now)
                || runtime.can_return(OfflineMode::Disconnected, self.network.session_id(), now))
        {
            // Finish on the ticker thread so a local tick cannot present an offline
            // effect after the restored authority has taken over.
            drop(runtime);
            if let Err(error) = self.change_temporary(app, OfflineChange::Return(OfflineMode::Disconnected)) {
                let mut runtime = self.runtime.lock().unwrap();
                if runtime.temporary == Some(OfflineMode::Disconnected) {
                    runtime.error = Some(error);
                    return false;
                }
            }
            return true;
        }
        if runtime.temporary.is_some() && runtime.last_checkpoint.elapsed() >= Duration::from_secs(5) {
            let st = state(app);
            let core = st.core.lock().unwrap();
            let _saved = self.save_client(&runtime, &core, runtime.temporary);
            #[cfg(debug_assertions)]
            if _saved.is_err() {
                runtime.warn_state("checkpoint_save_failed", "offline_progress_write");
            }
            runtime.last_checkpoint = now;
        }
        if runtime.role == "client" {
            runtime.report_device_status(frame, now, |activity| {
                self.network.send("DEVICE_STATUS", json!(activity)).is_ok()
            });
            let active = runtime.temporary.is_none();
            drop(runtime);
            if active {
                self.present(app, Vec::new());
            }
            return active;
        }
        if runtime.temporary.is_some() {
            return false;
        }
        self.request_video_activity(&mut runtime, &status, video_enabled, now);
        if runtime.host_gap(&status, now) {
            #[cfg(debug_assertions)]
            if runtime.diagnostics.start_gap() {
                let age = runtime.last_peer_status.map_or(0, |t| now.saturating_duration_since(t).as_millis());
                super::log_info!("lan state: projection_started reason=peer_status_gap role=host elapsed_ms={age}");
            }
            runtime.incomplete = true;
            runtime.clock = PresenceClock::new();
            runtime.sound_session = None;
            drop(runtime);
            self.present(app, Vec::new());
            return true;
        }
        #[cfg(debug_assertions)]
        if std::mem::take(&mut runtime.diagnostics.gap_open) {
            super::log_info!("lan state: peer_status_recovered reason=authenticated_status role=host");
        }
        let Some(mut group) = runtime.group.take() else {
            return true;
        };
        let now = Instant::now();
        let peers: Vec<_> = runtime.member_activity(&status, now).collect();
        let local = runtime.activity;
        runtime.sound_session = runtime.sound_recipient(peers.iter().copied());
        let (sample, protect, incomplete) = runtime.clock.sample(now, local, peers.iter().map(|(_, activity)| *activity));
        runtime.incomplete = incomplete;
        let st = state(app);
        let mut core = st.core.lock().unwrap();
        let lang = i18n::resolve(&core.settings.language);
        core.e.smart_fullscreen = protect == Some(Protection::Fullscreen);
        let mono = runtime.clock_now();
        let elapsed = runtime
            .last_tick
            .replace(mono)
            .map_or(1, |last| mono.saturating_sub(last) as u64);
        if elapsed == 0 {
            runtime.group = Some(group);
            return true;
        }
        let before = group.clone();
        if core.e.brk.is_some() && elapsed <= 3 {
            core.e.group_break_presented |= can_overlay(local) || peers.iter().any(|(_, activity)| can_overlay(*activity));
        }
        let sample = if elapsed <= 3 { sample } else { None };
        let end_utc = engine::now_epoch();
        let interval_start = end_utc - 1;
        let interval_day = group_day(&group.time_zone, interval_start);
        let old_screen_secs = core.stats.days.get(&interval_day).map_or(0, |day| day.screen_secs);
        // Suppress repeats only while the previous occurrence is actionable.
        // An occurrence expiring on this tick must not block its next interval.
        core.visible_reminders.clear();
        core.visible_reminders.extend(group.occurrences.iter()
            .filter(|o| o.expires_at > end_utc).map(|o| o.reminder_id.clone()));
        let mut effects = core.tick_group_at(
            sample,
            protect.map(|p| i18n::tr(lang, p.label(), &[])),
            mono,
            elapsed,
            end_utc,
            runtime.planned_clock_secs(),
        );
        if core
            .stats
            .days
            .get(&interval_day)
            .is_some_and(|day| day.screen_secs > old_screen_secs)
        {
            group.record_work(interval_start, incomplete);
        }
        if incomplete {
            core.stats.on_date(interval_day).incomplete_secs += 1;
        }
        let saved = self.advance(&mut runtime, &mut group, &mut core, &mut effects, None);
        if saved.is_err() {
            core.e = before.engine.clone();
            core.stats = before.stats.clone();
            group = before;
        } else {
            runtime.last_authority_tick = Some(now);
        }
        runtime.group = Some(group);
        drop(core);
        drop(runtime);
        if saved.is_ok() {
            let stats_changed = effects.iter().any(|effect| matches!(effect, Effect::SaveStats));
            self.publish(app, stats_changed);
            self.present(app, effects);
        }
        true
    }

    fn advance(
        &self,
        runtime: &mut Runtime,
        group: &mut Authority,
        core: &mut Core,
        effects: &mut Vec<Effect>,
        action: Option<(&str, &mut ActionResult, bool)>,
    ) -> Result<(), String> {
        let next = |g: &mut Authority| {
            g.occurrence_seq += 1;
            g.occurrence_seq
        };
        let prebreak_changed = group.update_prebreak(effects);
        let mut changed = action.is_some() || prebreak_changed
            || group.engine.planned_clock_skips != core.e.planned_clock_skips;
        let now = engine::now_epoch();
        let today = crate::stats::group_time_at(&group.time_zone, now)
            .format("%Y-%m-%d")
            .to_string();
        if core.stats.days.get(&today).map_or(0, |d| d.natural_breaks)
            > group.stats.days.get(&today).map_or(0, |d| d.natural_breaks)
        {
            let id = next(group);
            group.event("natural_break_detected", id);
            changed = true;
        }
        for effect in effects.iter() {
            match effect {
                Effect::StartBreak => {
                    let id = next(group);
                    group.break_id = Some(id);
                    core.e.group_break_presented = can_overlay(runtime.activity)
                        || runtime
                            .member_activity(&self.network.status(), Instant::now())
                            .any(|(_, activity)| can_overlay(activity));
                    group.event("break_started", id);
                    changed = true;
                }
                Effect::EndBreak { .. } => {
                    if let Some(id) = group.break_id.take() {
                        let kind = match effects.iter().find_map(|e| match e {
                            Effect::Hook { event, .. } => Some(*event),
                            _ => None,
                        }) {
                            Some("break-end") => "break_completed",
                            Some("break-interrupted") => "break_interrupted",
                            _ => "break_skipped",
                        };
                        group.event(kind, id);
                        changed = true;
                    }
                }
                Effect::ShowReminders(items) => {
                    for r in items {
                        let id = next(group);
                        group.occurrences.push(Occurrence {
                            id,
                            reminder_id: r.id.clone(),
                            expires_at: now + if r.sticky { 120 } else { 15 },
                        });
                        group.event("reminder_shown", id);
                        runtime.reminder_previews.enqueue(now, id, r);
                    }
                    runtime.reminder_previews.allow_playback(now, &mut group.occurrences, core.settings.wellness.combine);
                    changed = true;
                }
                Effect::SaveStats => changed = true,
                _ => {}
            }
        }
        let expired: Vec<_> = group
            .occurrences
            .iter()
            .filter(|o| o.expires_at <= now)
            .map(|o| o.id)
            .collect();
        for id in expired {
            group.occurrences.retain(|o| o.id != id);
            group.event("reminder_expired", id);
            changed = true;
        }
        if group.engine.work_secs > core.e.work_secs
            || group.engine.short_count != core.e.short_count
            || group.break_id.is_some() != group.engine.brk.is_some()
            || group.engine.tray_cycle_id != core.e.tray_cycle_id
        {
            group.cycle_id += 1;
            changed = true;
        }
        if let Some((device_id, reply, include_context)) = action {
            reply.tray_receipt = include_context.then(|| TrayActionReceipt {
                epoch: group.host_epoch,
                cycle_id: group.cycle_id,
                break_id: group.break_id,
                target: (&core.snapshot()).into(),
            });
            group.remember_action(device_id, reply);
        }
        group.revision += 1;
        group.engine = core.e.clone();
        group.stats = core.stats.clone();
        group.saved_at = now;
        group.pause_remaining = core
            .e
            .pause
            .flatten()
            .map(|deadline| deadline.saturating_sub(runtime.clock_now()).max(0) as u64);
        if changed
            || runtime.last_checkpoint.elapsed() >= Duration::from_secs(5)
            || runtime.error.is_some()
        {
            if let Err(error) = lan_state::write(
                &self.group_path(&group.group_id, "authority-v1.json"),
                group,
            ) {
                let message = format!("Cannot save group data: {error}");
                runtime.error = Some(message.clone());
                runtime.received = None;
                return Err(message);
            }
            runtime.last_checkpoint = Instant::now();
            runtime.error = None;
        }
        Ok(())
    }

    fn publish(&self, app: &AppHandle, full: bool) {
        self.publish_to(app, full, None);
    }

    fn publish_to(&self, app: &AppHandle, full: bool, recipient: Option<Uuid>) {
        let mut runtime = self.runtime.lock().unwrap();
        let Some(g) = &runtime.group else { return };
        let status = self.network.status();
        if !status.online || runtime.error.is_some() || runtime.temporary.is_some() || runtime.host_gap(&status, Instant::now()) {
            return;
        }
        let st = state(app);
        let core = st.core.lock().unwrap();
        let mut snapshot = core.snapshot();
        snapshot.break_id = g.break_id;
        snapshot.sync = Some(runtime.sync_view(&status));
        if let Some(break_info) = &mut snapshot.brk {
            // A device's custom display text is local decoration.
            break_info.message.clear();
        }
        let update = Update {
            group_id: g.group_id.clone(),
            host_epoch: g.host_epoch,
            revision: g.revision,
            config_revision: g.config_revision,
            server_time_ms: chrono::Utc::now().timestamp_millis(),
            snapshot,
            cadence: Some(core.offline_cadence()),
            prebreak: g.prebreak_visible,
            cycle_id: g.cycle_id,
            peer_sound: false,
            incomplete: runtime.incomplete,
            occurrences: g.occurrences.clone(),
            sequence: g.events.back().map_or(0, |e| e.sequence),
        };
        let extra = if full || g.revision % 5 == 0 {
            Some((
                json!(ConfigSnapshot::from(g)),
                json!(History {
                    group_id: g.group_id.clone(),
                    host_epoch: g.host_epoch,
                    revision: g.revision,
                    time_zone: g.time_zone.clone(),
                    report_day: Some(group_day(&g.time_zone, update.server_time_ms.div_euclid(1000))),
                    work_mins: Some(core.settings.work_mins),
                    stats: g.stats.clone()
                }),
            ))
        } else {
            None
        };
        let events: Vec<_> = g
            .events
            .iter()
            .rev()
            .take(64)
            .take_while(|event| full || event.sequence > runtime.sent_event)
            .collect();
        let events_frame = (!events.is_empty()).then(|| {
            json!({
                "group_id": g.group_id, "host_epoch": g.host_epoch,
                "events": events.into_iter().rev().collect::<Vec<_>>()
            })
        });
        drop(core);
        let send = |kind, body| match recipient {
            Some(session) => self.network.send_for_session(session, kind, body),
            None => self.network.send(kind, body),
        };
        if let Some((config, stats)) = extra {
            let _ = send("CONFIG_UPDATE", config);
            let _ = send("STATS_SYNC", stats);
        }
        if let Some(frame) = events_frame {
            if send("STATE_EVENT", frame).is_ok() && recipient.is_none() {
                runtime.sent_event = update.sequence;
            }
        }
        let mut snapshot = json!(update);
        for session in status.members.iter().filter_map(|member| member.session) {
            if recipient.is_none_or(|recipient| recipient == session) {
                snapshot["peer_sound"] = Value::Bool(runtime.sound_session == Some(session));
                let _ = self.network.send_for_session(session, "STATE_SNAPSHOT", snapshot.clone());
            }
        }
    }

    fn queue_assets(&self, runtime: &mut Runtime) {
        let root = self.asset_root(&runtime.group_id);
        runtime.missing_assets = runtime
            .config_assets()
            .iter()
            .filter_map(|entry| {
                let asset = &entry.asset;
                let dir = asset.cache_dir(&root).ok()?;
                (!asset.matches_file(&dir).unwrap_or(false)).then(|| asset.clone())
            })
            .collect();
        if runtime
            .download
            .as_ref()
            .is_some_and(|transfer| !runtime.missing_assets.contains(&transfer.asset))
        {
            runtime.download = None;
        }
    }

    fn request_asset(&self) {
        let mut runtime = self.runtime.lock().unwrap();
        let Some(session) = runtime.config_session.session else { return };
        if runtime.role != "client" || !runtime.config_session.received || self.network.session_id() != Some(session) {
            return;
        }
        if runtime.download.is_none() {
            if let Some(asset) = runtime.missing_assets.pop() {
                runtime.download = IncomingAsset::new(asset).ok();
            }
        }
        let Some(transfer) = &mut runtime.download else {
            return;
        };
        if transfer
            .requested_at
            .is_some_and(|at| at.elapsed() < Duration::from_secs(2))
        {
            return;
        }
        let request = AssetRequest {
            asset: transfer.asset.clone(),
            index: transfer.next_index,
        };
        if self.network.send_for_session(session, "ASSET_REQUEST", json!(request)).is_ok() {
            transfer.requested_at = Some(Instant::now());
        }
    }

    fn receive_asset(&self, app: &AppHandle, session: Uuid, chunk: WireChunk) {
        let mut runtime = self.runtime.lock().unwrap();
        if runtime.config_session.session != Some(session) || self.network.session_id() != Some(session) {
            return;
        }
        let Some(transfer) = &mut runtime.download else {
            return;
        };
        if transfer.asset != chunk.asset || transfer.next_index != chunk.index {
            return;
        }
        let result = transfer.push(chunk);
        if let Ok(false) = result {
            return;
        }
        let transfer = runtime.download.take().unwrap();
        runtime
            .missing_assets
            .retain(|asset| *asset != transfer.asset);
        let root = self.asset_root(&runtime.group_id);
        let saved = result
            .and_then(|_| transfer.asset.cache_dir(&root))
            .and_then(|dir| transfer.assembly.install(&dir));
        if saved.is_err() {
            runtime.missing_assets.push(transfer.asset);
        }
        drop(runtime);
        match saved {
            Ok(()) => {
                let _ = app.emit("sync-assets", ());
            }
            Err(_error) => super::log_warn!("couldn't store LAN setting asset: {_error}"),
        }
    }

    fn accept_asset_upload(&self, session: Uuid, upload: AssetUpload) -> ActionResult {
        let mut runtime = self.runtime.lock().unwrap();
        let result = (|| {
            if self.network.session_peer(session).is_none()
                || runtime.group_id != upload.group_id
                || runtime.config_epoch() != Some(upload.host_epoch)
                || upload.request_id.is_empty()
                || upload.request_id.len() > 128
            {
                return Err("Invalid settings asset upload".into());
            }
            let client = runtime.clients.entry(session).or_default();
            if upload.chunk.index == 0 {
                client.upload = Some(IncomingAsset::new(upload.chunk.asset.clone())?);
            }
            let transfer = client.upload
                .as_mut()
                .ok_or("Settings asset upload did not start")?;
            if transfer.asset != upload.chunk.asset || transfer.next_index != upload.chunk.index {
                return Err("Unexpected settings asset chunk".into());
            }
            transfer.push(upload.chunk)?;
            Ok(())
        })();
        ActionResult {
            request_id: upload.request_id,
            error: result.err(),
            tray_receipt: None,
        }
    }

    fn receive(&self, app: &AppHandle, kind: &str, payload: Value, receipt: SnapshotReceipt) {
        if self.network.session_peer(receipt.session).is_none() || receipt.at.elapsed() >= STALE {
            return;
        }
        let active_role = self.runtime.lock().unwrap().role.clone();
        match (active_role.as_str(), kind) {
            ("client", "VIDEO_ACTIVITY_REQUEST") => {
                if let Ok(request) = serde_json::from_value(payload) {
                    self.reply_video_activity(app, request, receipt.session);
                }
            }
            ("host", "VIDEO_ACTIVITY_REPLY") => {
                if let Ok(reply) = serde_json::from_value(payload) {
                    let mut runtime = self.runtime.lock().unwrap();
                    if self.network.session_peer(receipt.session).is_some() {
                        if let Some(client) = runtime.clients.get_mut(&receipt.session) {
                            client.accept_video_activity(receipt.at, reply);
                        }
                    }
                }
            }
            ("host", "DEVICE_STATUS") => {
                if let Ok(status) = serde_json::from_value(payload) {
                    let mut runtime = self.runtime.lock().unwrap();
                    if self.network.session_peer(receipt.session).is_some() {
                        let client = runtime.clients.entry(receipt.session).or_default();
                        client.accept_activity(receipt.at, status);
                        runtime.last_peer_status = Some(runtime.last_peer_status.map_or(receipt.at, |last| last.max(receipt.at)));
                    }
                }
            }
            ("host", "ACTION_REQUEST") => {
                if let Ok(request) = serde_json::from_value(payload) {
                    let runtime = self.runtime.lock().unwrap();
                    let result = self.handle_action(app, runtime, request, Some(receipt));
                    let _ = self.network.send_for_session(receipt.session, "ACTION_RESULT", json!(result));
                }
            }
            ("host", "CONFIG_UPDATE") => {
                if let Ok(request) = serde_json::from_value(payload) {
                    let result = self.handle_config(app, receipt.session, request);
                    let _ = self.network.send_for_session(receipt.session, "ACTION_RESULT", json!(result));
                }
            }
            ("host", "ASSET_UPLOAD") => {
                if let Ok(upload) = serde_json::from_value(payload) {
                    let result = self.accept_asset_upload(receipt.session, upload);
                    let _ = self.network.send_for_session(receipt.session, "ACTION_RESULT", json!(result));
                }
            }
            ("host", "ASSET_REQUEST") => {
                if let Ok(request) = serde_json::from_value::<AssetRequest>(payload) {
                    let runtime = self.runtime.lock().unwrap();
                    if runtime
                        .config_assets()
                        .iter()
                        .any(|entry| entry.asset == request.asset)
                    {
                        let root = self.asset_root(&runtime.group_id);
                        drop(runtime);
                        if let Ok(chunk) = request
                            .asset
                            .cache_dir(&root)
                            .and_then(|dir| request.asset.read_chunk(&dir, request.index))
                        {
                            let _ = self.network.send_for_session(receipt.session, "ASSET_CHUNK", json!(chunk));
                        }
                    }
                }
            }
            ("client", "ASSET_CHUNK") => {
                if let Ok(chunk) = serde_json::from_value(payload) {
                    self.receive_asset(app, receipt.session, chunk);
                }
            }
            ("host", "RESYNC_REQUEST") => self.publish_to(app, true, Some(receipt.session)),
            ("client", "ACTION_RESULT") => {
                if let Ok(result) = serde_json::from_value::<ActionResult>(payload) {
                    let mut runtime = self.runtime.lock().unwrap();
                    if let Some(reply) = runtime.take_reply(&result.request_id, receipt.session) {
                        let _ = reply.sender.send(result);
                    }
                }
            }
            ("client", "CONFIG_UPDATE") => {
                if let Ok(update) = serde_json::from_value::<ConfigSnapshot>(payload) {
                    let _result = self.accept_config_snapshot(app, update, receipt);
                    #[cfg(debug_assertions)]
                    if let Err(error) = _result {
                        super::log_warn!("lan settings: snapshot_rejected reason={error}");
                    }
                }
            }
            ("host", "CONFIG_READY") => {
                let mut runtime = self.runtime.lock().unwrap();
                if let Some(group) = &runtime.group {
                    let revision = payload.get("revision").and_then(Value::as_u64);
                    if payload.get("epoch").and_then(Value::as_u64) == Some(group.host_epoch)
                        && revision == Some(group.config_revision)
                    {
                        runtime.clients.entry(receipt.session).or_default().ready_config = revision;
                        #[cfg(debug_assertions)]
                        super::log_info!("lan settings: peer_reconciled role=host config_revision={}", revision.unwrap());
                    }
                }
            }
            ("client", "STATS_SYNC") => {
                if let Ok(history) = serde_json::from_value::<History>(payload) {
                    let mut runtime = self.runtime.lock().unwrap();
                    if history.group_id != self.network.status().group_id
                        || (history.host_epoch, history.revision)
                            <= (runtime.history.host_epoch, runtime.history.revision)
                    {
                        return;
                    }
                    let _ = lan_state::write(
                        &self.group_path(&history.group_id, "history-v1.json"),
                        &history,
                    );
                    let tray_source = (runtime.active_client() && runtime.group_id == history.group_id)
                        .then(|| runtime.tray_epoch_source(history.host_epoch));
                    runtime.history = history;
                    drop(runtime);
                    if let Some(source) = tray_source {
                        let _ = app.emit_to("popover", "tray-stats-changed", source);
                    }
                }
            }
            ("client", "STATE_EVENT") => {
                let mut runtime = self.runtime.lock().unwrap();
                let Some(epoch) = payload.get("host_epoch").and_then(Value::as_u64) else {
                    return;
                };
                if payload.get("group_id").and_then(Value::as_str)
                    != Some(runtime.group_id.as_str())
                    || runtime
                        .replica
                        .as_ref()
                        .is_some_and(|replica| epoch < replica.host_epoch)
                {
                    return;
                }
                if let Some(sequence) = payload
                    .get("events")
                    .and_then(Value::as_array)
                    .and_then(|e| e.last())
                    .and_then(|e| e.get("sequence"))
                    .and_then(Value::as_u64)
                {
                    runtime.received_event = runtime.received_event.max(sequence);
                }
            }
            ("client", "STATE_SNAPSHOT") => {
                if let Ok(mut update) = serde_json::from_value::<Update>(payload) {
                    let mut runtime = self.runtime.lock().unwrap();
                    let now = Instant::now();
                    if !runtime.accepts_snapshot(&update, receipt, self.network.session_id(), now) {
                        return;
                    }
                    let missing_events = update.sequence > runtime.received_event
                        && runtime
                            .replica
                            .as_ref()
                            .is_some_and(|r| r.sequence < update.sequence);
                    if missing_events {
                        let _ = self.network.send(
                            "RESYNC_REQUEST",
                            json!({"after_sequence":runtime.received_event}),
                        );
                    }
                    let first = runtime.received.is_none();
                    #[cfg(debug_assertions)]
                    {
                        let elapsed = runtime.snapshot_age(now);
                        let offline = runtime.temporary;
                        if let Some(event) = runtime.diagnostics.fresh_snapshot(first, offline, elapsed) {
                            super::log_info!("{}", state_log_line(event, "accepted_authority", elapsed, Some(&update)));
                        }
                    }
                    runtime.last_snapshot = receipt.at;
                    runtime.received = Some(receipt);
                    runtime.accepted_tray_replica = true;
                    runtime.one_way_delay = self.network.estimated_rtt().unwrap_or_default().min(STALE) / 2;
                    runtime.incomplete = update.incomplete;
                    let active = runtime.temporary.is_none();
                    if active {
                        let st = state(app);
                        let mut core = st.core.lock().unwrap();
                        localize_break_message(&mut update.snapshot, &core.settings);
                        core.e.brk = update.snapshot.brk.clone();
                    }
                    runtime.replica = Some(update);
                    if first || runtime.last_checkpoint.elapsed() >= Duration::from_secs(5) {
                        let st = state(app);
                        let core = st.core.lock().unwrap();
                        let _saved = self.save_client(&runtime, &core, runtime.temporary);
                        #[cfg(debug_assertions)]
                        if _saved.is_err() {
                            runtime.warn_state("checkpoint_save_failed", "client_progress_write");
                        }
                        runtime.last_checkpoint = now;
                    }
                    drop(runtime);
                    if active {
                        self.present(app, Vec::new());
                    }
                }
            }
            _ => {}
        }
    }

    fn present(&self, app: &AppHandle, mut effects: Vec<Effect>) {
        let _presentation = self.presentation.lock().unwrap();
        let mut runtime = self.runtime.lock().unwrap();
        if runtime.role == "standalone" || runtime.temporary.is_some() {
            return;
        }
        let is_client = runtime.active_client();
        let is_live = if is_client { runtime.live() }
            else { !runtime.host_gap(&self.network.status(), Instant::now()) };
        let presentable = is_live && runtime.activity.can_present();
        let (id, prebreak, breaks, occurrences) = if let Some(g) = &runtime.group {
            (
                g.break_id,
                g.prebreak_visible,
                g.engine.brk.clone(),
                g.occurrences.clone(),
            )
        } else if let Some(u) = &runtime.replica {
            (
                u.snapshot.break_id,
                u.prebreak,
                u.snapshot.brk.clone(),
                u.occurrences.clone(),
            )
        } else {
            (None, false, None, Vec::new())
        };
        let quiet = runtime
            .activity
            .protection
            .is_some_and(Protection::suppress_overlay);
        let show_prebreak = presentable && !quiet && prebreak && id.is_none();
        effects.retain(|e| match e {
            Effect::StartBreak | Effect::EndBreak { .. } | Effect::ShowReminders(_)
            | Effect::ShowPrebreak | Effect::SaveStats => false,
            Effect::HidePrebreak => !show_prebreak,
            Effect::Lock | Effect::Haptic(_) => presentable && !quiet,
            _ => true,
        });
        let retain_offline_overlay = !is_live && runtime.activity.can_present();
        let notify = runtime.update_break_overlay(
            id,
            breaks.as_ref(),
            presentable,
            retain_offline_overlay,
            quiet,
            &mut effects,
        );
        if show_prebreak != runtime.prebreak {
            runtime.prebreak = show_prebreak;
            if show_prebreak {
                effects.push(Effect::ShowPrebreak);
            } else if !effects.iter().any(|e| matches!(e, Effect::HidePrebreak)) {
                effects.push(Effect::HidePrebreak);
            }
        }
        let mut reminders = Vec::new();
        let active_ids: Vec<_> = if is_live && id.is_none() {
            occurrences.iter().map(|o| o.id).collect()
        } else {
            Vec::new()
        };
        if is_live {
            runtime.seen_occurrences.retain(|id| active_ids.contains(id));
        }
        if presentable && !quiet && id.is_none() {
            let st = state(app);
            let core = st.core.lock().unwrap();
            for occurrence in occurrences {
                if runtime.seen_occurrences.insert(occurrence.id) {
                    if let Some(r) = core
                        .settings
                        .all_reminders()
                        .into_iter()
                        .find(|r| r.id == occurrence.reminder_id)
                    {
                        let mut reminder = r.clone();
                        let can_play = if is_client {
                            runtime.replica.as_ref().is_some_and(|u| u.peer_sound)
                        } else {
                            runtime.sound_session.is_none()
                        };
                        if !can_play {
                            reminder.sound = "none".into();
                        }
                        reminders.push(PresentedReminder {
                            reminder,
                            occurrence_id: Some(occurrence.id),
                        });
                    }
                }
            }
        }
        drop(runtime);
        if notify {
            #[cfg(debug_assertions)]
            if let Some(id) = id {
                super::log_info!("lan state: quiet_break_notification break_id={id}");
            }
            super::notify_break_quiet(app);
        }
        if !reminders.is_empty() {
            super::show_presented_reminders(app, reminders);
        }
        let _ = app.emit("sync-reminders", active_ids);
        apply(app, effects);
    }

    pub fn spawn(app: AppHandle) {
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_millis(80));
            let st = state(&app);
            let sync = &st.lan;
            let status = sync.network.status();
            if status.role != sync.runtime.lock().unwrap().role
                && (status.connection != "offline" || status.role == "standalone")
            {
                if let Err(error) = sync.ensure_role(&app) {
                    sync.runtime.lock().unwrap().error = Some(error);
                    let _ = sync.network.leave();
                }
                let _ = app.emit("sync-status", ());
            }
            for event in sync.network.drain() {
                match event {
                    lan::LanEvent::Connected { session } => {
                        if sync.network.status().role == "client" {
                            let runtime = sync.runtime.lock().unwrap();
                            let activity = runtime.peer_device_status();
                            let _ = sync.network.send_for_session(session, "DEVICE_STATUS", json!(activity));
                        } else {
                            sync.publish_to(&app, true, Some(session));
                        }
                        let _ = app.emit("sync-status", ());
                    }
                    lan::LanEvent::Disconnected { session } => {
                        let mut runtime = sync.runtime.lock().unwrap();
                        if runtime.role == "host" {
                            if let Some(id) = session {
                                runtime.clients.remove(&id);
                            }
                            drop(runtime);
                            let _ = app.emit("sync-status", ());
                            continue;
                        }
                        runtime.disconnect_client_session(session);
                        let active = runtime.active_client();
                        drop(runtime);
                        if active {
                            sync.present(&app, Vec::new());
                        }
                        let _ = app.emit("sync-status", ());
                    }
                    lan::LanEvent::Message { kind, payload, session, at } => {
                        sync.receive(&app, &kind, payload, SnapshotReceipt { session, at });
                    }
                    lan::LanEvent::BreakScreen {
                        session,
                        at,
                        control,
                    } => {
                        sync.receive_screen_control(&app, session, at, control);
                    }
                }
            }
            sync.pump_config(&app);
            sync.request_asset();
        });
    }
}

fn apply_local_setting_changes(target: &mut Settings, base: &Settings, desired: &Settings) -> bool {
    let mut changed = false;
    for (field, old, new) in [
        (
            &mut target.hooks.on_break_start,
            &base.hooks.on_break_start,
            &desired.hooks.on_break_start,
        ),
        (
            &mut target.hooks.on_break_end,
            &base.hooks.on_break_end,
            &desired.hooks.on_break_end,
        ),
        (
            &mut target.skipped_update,
            &base.skipped_update,
            &desired.skipped_update,
        ),
    ] {
        if old != new {
            field.clone_from(new);
            changed = true;
        }
    }
    for (field, old, new) in [
        (&mut target.onboarded, base.onboarded, desired.onboarded),
        (
            &mut target.shortcuts_opt_in,
            base.shortcuts_opt_in,
            desired.shortcuts_opt_in,
        ),
        (
            &mut target.check_updates,
            base.check_updates,
            desired.check_updates,
        ),
    ] {
        if old != new {
            *field = new;
            changed = true;
        }
    }
    changed
}

fn new_authority(group_id: String, settings: &Settings) -> Authority {
    Authority {
        group_id,
        time_zone: crate::stats::group_time_zone(),
        host_epoch: 0,
        revision: 0,
        config_revision: 1,
        config: SharedConfig::from_settings(settings),
        setting_entries: SettingEntries::from_settings(
            settings,
            1,
            chrono::Utc::now().timestamp_millis(),
        ),
        setting_assets: None,
        saved_at: engine::now_epoch(),
        engine: Default::default(),
        prebreak_visible: false,
        stats: Stats::default(),
        break_id: None,
        cycle_id: 1,
        occurrence_seq: 0,
        occurrences: Vec::new(),
        actions: Default::default(),
        events: Default::default(),
        work_intervals: Default::default(),
        pause_remaining: None,
    }
}

fn group_day(zone: &str, utc_seconds: i64) -> String {
    crate::stats::group_time_at(zone, utc_seconds).format("%Y-%m-%d").to_string()
}

fn replica_report_day(history: &History, replica: Option<&Update>) -> Option<String> {
    if let Some(snapshot) = replica.filter(|s| {
        s.group_id == history.group_id && !history.time_zone.is_empty()
            && (s.host_epoch, s.revision) >= (history.host_epoch, history.revision)
    }) {
        return Some(group_day(&history.time_zone, snapshot.server_time_ms.div_euclid(1000)));
    }
    // Old offline caches did not include a sampling date. Their latest recorded
    // day is the most recent one we can establish without the host's clock.
    history.report_day.clone().or_else(|| history.stats.days.keys().next_back().cloned())
}

fn localize_break_message(snapshot: &mut Snapshot, settings: &Settings) {
    if let Some(b) = &mut snapshot.brk {
        b.message = settings.messages.iter().find(|m| !m.trim().is_empty()).cloned()
            .unwrap_or_else(|| "Rest your eyes for a moment.".into());
    }
}

fn has_local_break_overlay(app: &AppHandle) -> bool {
    state(app).break_wins.lock().unwrap().list.iter()
        .any(|(label, _, _)| app.get_webview_window(label).is_some())
}

fn decorate(runtime: &Runtime, snapshot: &mut Snapshot, network: &lan::LanStatus, language: &str) {
    if runtime.role == "standalone" {
        return;
    }
    let connection = runtime.connection(network);
    snapshot.sync = Some(runtime.sync_view(network));
    if let Some(g) = runtime.group.as_ref().filter(|_| runtime.temporary.is_none()) {
        snapshot.break_id = g.break_id;
        let now = Instant::now();
        if runtime.host_gap(network, now) {
            let elapsed = runtime.last_authority_tick.map_or(Duration::ZERO, |t| now.saturating_duration_since(t)).min(STALE);
            let server_ms = chrono::Utc::now().timestamp_millis().saturating_sub(elapsed.as_millis() as i64);
            project_countdown(snapshot, elapsed.as_secs(), server_ms, language);
        }
    }
    if let Some(update) = runtime.replica.as_ref().filter(|_| runtime.active_client()) {
        let elapsed = runtime.projection_age(Instant::now()).as_secs();
        project_countdown(snapshot, elapsed, update.server_time_ms, language);
    }
    if runtime.active_client() && connection != "connected"
        && (runtime.replica.is_none() || runtime.snapshot_age(Instant::now()) >= STALE) {
        snapshot.label = if i18n::resolve(language) == "zh" {
            "未同步".into()
        } else {
            "Not synced".into()
        };
    }
}

// Work on a clone for display. Reaching zero cannot change the phase, enable an
// action or start a new break; the accepted authoritative snapshot owns those.
fn project_countdown(snapshot: &mut Snapshot, seconds: u64, server_ms: i64, language: &str) {
    let lang = i18n::resolve(language);
    let label = |key, left| i18n::tr(lang, key, &[("t", &engine::fmt_dur(left))]);
    match snapshot.phase {
        "working" if snapshot.next_break_in > 0 && !snapshot.holding => {
            let step = seconds.min(snapshot.next_break_in as u64);
            snapshot.next_break_in -= step as i64;
            snapshot.work_secs = snapshot.work_secs.saturating_add(step);
            if let Some(f) = &mut snapshot.focus {
                f.secs_left = f.secs_left.saturating_sub(step);
            }
            snapshot.label = if snapshot.next_break_in == 0 {
                snapshot.can_extend_break = Some(false);
                i18n::tr(lang, "Break starting soon", &[])
            } else {
                label(if snapshot.next_is_long { "Next long break in {t}" } else { "Next break in {t}" },
                    snapshot.next_break_in as u64)
            };
        }
        "break" => {
            if let Some(b) = &mut snapshot.brk {
                let step = b.remaining().min(seconds);
                b.elapsed_secs += step;
                snapshot.skip_in = snapshot.skip_in.saturating_sub(step);
                if let Some(f) = snapshot.focus.as_mut().filter(|f| f.phase == "break") {
                    f.secs_left = b.remaining();
                }
                snapshot.label = label("On a break — {t}", b.remaining());
            }
        }
        "paused" => {
            if let Some(until) = snapshot.paused_until.filter(|t| *t >= 0) {
                let left = snapshot.paused_remaining_secs.unwrap_or_else(|| {
                    until.saturating_sub(server_ms.div_euclid(1000)).max(0) as u64
                }).saturating_sub(seconds);
                snapshot.paused_remaining_secs = Some(left);
                snapshot.label = label("Paused — resumes in {t}", left);
            }
        }
        _ => {}
    }
}

fn can_overlay(device: DeviceStatus) -> bool {
    device.can_present() && !device.protection.is_some_and(Protection::suppress_overlay)
}

fn validate_extend(core: &Core, minutes: Option<i64>) -> Result<(), &'static str> {
    if !matches!(minutes, Some(1 | 5 | 15)) {
        return Err("Invalid timer action");
    }
    if !core.can_extend_break() {
        return Err("The next break cannot be postponed now");
    }
    Ok(())
}

fn validate_tray_action(core: &Core, name: &str, arg: Option<i64>) -> Result<(), &'static str> {
    match name {
        "extend_break_countdown" => return validate_extend(core, arg),
        "pause" if matches!(arg, None | Some(30 | 60 | 120)) => {}
        "take_break" | "start_now" | "skip" | "resume" | "pause_tomorrow" | "toggle_focus" if arg.is_none() => {}
        _ => return Err("Invalid timer action"),
    }
    match name {
        "take_break" | "start_now" | "skip" | "pause" | "pause_tomorrow" | "resume" if core.e.brk.is_some() => {
            Err("A break is already running")
        }
        "start_now" if !core.e.prebreak_shown => Err("State updated"),
        "skip" if core.settings.skip_difficulty == "hardcore" => Err("This break cannot be skipped yet"),
        "pause" | "pause_tomorrow" if core.e.pause.is_some() => Err("State updated"),
        "resume" if core.e.pause.is_none() => Err("State updated"),
        _ => Ok(()),
    }
}

fn validate_action(
    group: &Authority,
    core: &Core,
    request: &ActionRequest,
) -> Result<(), &'static str> {
    if request.request_id.is_empty()
        || request.request_id.len() > 128
        || !super::is_timer_action(&request.name)
        || request.arg.is_some_and(|n| !(0..=1440).contains(&n))
    {
        return Err("Invalid timer action");
    }
    if request.host_epoch != group.host_epoch {
        return Err("State updated");
    }
    if request.tray_target.is_some() || request.name == "extend_break_countdown" {
        if request.cycle_id != group.cycle_id || request.break_id != group.break_id {
            return Err("State updated");
        }
        if let Some(target) = &request.tray_target {
            if request.name == "start_now" && !group.prebreak_visible {
                return Err("State updated");
            }
            let actual = TrayActionTarget::from(&core.snapshot());
            if target.phase != actual.phase
                || (target.next_kind.is_some() && target.next_kind != actual.next_kind)
            {
                return Err("State updated");
            }
            return validate_tray_action(core, &request.name, request.arg);
        }
    }
    match request.name.as_str() {
        "extend_break_countdown" => validate_extend(core, request.arg)?,
        "reminder_done" | "reminder_dismiss" => {
            if !group
                .occurrences
                .iter()
                .any(|o| Some(o.id) == request.occurrence_id && o.expires_at > engine::now_epoch())
            {
                return Err("State updated");
            }
        }
        "skip" | "skip_held" | "end_break" | "snooze" | "start_now" => {
            if request.break_id != group.break_id || request.cycle_id != group.cycle_id {
                return Err("State updated");
            }
            if group.break_id.is_some() {
                if matches!(request.name.as_str(), "snooze" | "start_now") {
                    return Err("A break is already running");
                }
                let snap = core.snapshot();
                if !snap.can_skip && !snap.can_end {
                    return Err("This break cannot be skipped yet");
                }
            } else if matches!(request.name.as_str(), "skip_held" | "end_break") {
                return Err("State updated");
            }
        }
        "pause" | "pause_tomorrow" | "toggle_pause" if group.break_id.is_some() => {
            return Err("A break is already running")
        }
        _ => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejoining_refreshes_prejoin_settings_but_resuming_keeps_the_backup() {
        let dir = tempfile::tempdir().unwrap();
        let app = LanApp::new(dir.path().into(), &dir.path().join("settings.json"));
        let id = uuid::Uuid::new_v4().to_string();
        let backup = app.group_path(&id, "prejoin-settings.json");
        let mut config = LocalConfig::default();
        let mut settings = Settings { work_mins: 20, ..Default::default() };
        assert!(app.prepare_group_settings(&id, &settings, &mut config).unwrap());
        assert_eq!(Settings::load(&backup).work_mins, 20);

        // Leave, change the local interval, then pair with the same host again.
        config.group = None;
        settings.work_mins = 27;
        assert!(app.prepare_group_settings(&id, &settings, &mut config).unwrap());
        assert_eq!(Settings::load(&backup).work_mins, 27);

        // Resuming a saved membership must not back up the host's shared values.
        settings.work_mins = 34;
        assert!(!app.prepare_group_settings(&id, &settings, &mut config).unwrap());
        assert_eq!(Settings::load(&backup).work_mins, 27);
        let metadata: SettingsFileMetadata = lan_state::read(&backup).unwrap();
        assert!(metadata.config.group.is_none());
    }

    #[test]
    fn reminder_expiry_allows_the_whole_queue_with_or_without_a_bubble() {
        let dir = tempfile::tempdir().unwrap();
        let app = LanApp::new(dir.path().into(), &dir.path().join("settings.json"));
        for (split, combine) in [(false, false), (false, true), (true, false), (true, true)] {
            let mut runtime = Runtime::new();
            let mut settings = Settings::default();
            settings.wellness.combine = combine;
            settings.wellness.blink.sticky = true;
            settings.wellness.custom = (0..5).map(|i| crate::settings::Reminder {
                id: format!("custom-{i}"), ..Default::default()
            }).collect();
            settings.wellness.custom[4].size = "large".into();
            let mut group = new_authority("test".into(), &settings);
            let mut core = Core::new(settings, Stats::default());
            let mut items: Vec<_> = core.settings.all_reminders().into_iter().cloned().collect();
            let mut deliver = |batch| {
                let mut effects = vec![Effect::ShowReminders(batch)];
                app.advance(&mut runtime, &mut group, &mut core, &mut effects, None).unwrap();
                group.saved_at
            };
            // A second delivery can arrive before the first previews finish.
            let started = if split {
                let rest = items.split_off(2);
                let start = deliver(items);
                deliver(rest);
                start
            } else {
                deliver(items)
            };
            let lifetime = |i: usize| group.occurrences[i].expires_at - started;
            // 3.8 + 3.9 + 5 × 2.9 seconds of playback, plus a possible 5 s summary.
            let minimum = if combine { 30 } else { 25 };
            assert!(lifetime(0) >= minimum);
            assert_eq!(lifetime(1), 120);
            assert!(lifetime(6) >= minimum);
            assert_eq!(group.events.len(), 7);
        }
    }

    #[test]
    fn peer_playback_counts_once_and_expires_from_the_host_request_time() {
        let mut runtime = Runtime::new();
        let (session, request) = (Uuid::new_v4(), Uuid::new_v4());
        let now = Instant::now();
        let later = |ms| now + Duration::from_millis(ms);
        let idle = DeviceStatus { presence: Presence::Idle, protection: None };
        let mut client = HostClient { video_request: Some((request, now)), ..HostClient::default() };
        client.accept_activity(later(250), idle);
        client.accept_video_activity(later(1200), VideoActivityReply { request, valid_ms: 2000 });
        client.accept_video_activity(later(1400), VideoActivityReply { request, valid_ms: 3000 });
        runtime.clients.insert(session, client);

        let video = runtime.fresh_client(Some(session), later(1999), MISSED_DEVICE_STATUS).unwrap();
        assert!(matches!(video.presence, Presence::Active(59)));
        let mut clock = PresenceClock::new();
        let (sample, protection, _) = clock.sample(later(1999), video, [video]);
        assert_eq!(sample, Some(59));
        let mut core = Core::new(Settings::default(), Stats::default());
        core.tick_group(sample, protection.map(|_| "test".into()), 1, 1);
        assert_eq!(core.e.work_secs, 1);

        let expired = runtime.fresh_client(Some(session), later(2000), MISSED_DEVICE_STATUS).unwrap();
        assert!(matches!(expired.presence, Presence::Idle));
        assert!(runtime.fresh_client(Some(Uuid::new_v4()), later(1999), MISSED_DEVICE_STATUS).is_none());
    }

    #[test]
    fn screen_invalidation_cancels_an_in_flight_video_reply() {
        let mut runtime = Runtime::new();
        let now = Instant::now();
        let (session, request) = (Uuid::new_v4(), Uuid::new_v4());
        let mut client = HostClient { video_request: Some((request, now)), ..HostClient::default() };
        let then = now + Duration::from_secs(1);
        client.accept_activity(now, DeviceStatus { presence: Presence::Locked, protection: None });
        client.accept_video_activity(then, VideoActivityReply { request, valid_ms: 3000 });
        client.accept_activity(then, DeviceStatus { presence: Presence::Idle, protection: None });
        runtime.clients.insert(session, client);
        assert!(matches!(runtime.fresh_client(Some(session), then, MISSED_DEVICE_STATUS).unwrap().presence, Presence::Idle));

        runtime.sample_local_activity(Some((false, false)), Some(80), true, None, then);
        assert!(matches!(runtime.activity.presence, Presence::Active(59)));
        runtime.sample_local_activity(Some((false, false)), Some(1), true, None, then);
        assert!(matches!(runtime.activity.presence, Presence::Active(1)));
        runtime.sample_local_activity(Some((true, false)), Some(1), true, None, then);
        assert!(matches!(runtime.activity.presence, Presence::Locked));
    }

    #[test]
    fn playback_preference_is_versioned_and_merges_with_offline_settings_after_restart() {
        let base = Settings::default();
        let mut host = SettingEntries::from_settings(&base, 1, 100);
        let online = Settings { video_playback_presence: true, ..base.clone() };
        let enabled = host.version_changes(setting_entries::changes(&base, &online), 101, "host").unwrap();
        host.merge_versioned(&enabled).unwrap();
        let mut client = base.clone();
        host.apply_to(&mut client).unwrap();
        assert!(client.video_playback_presence);

        let offline = Settings { video_playback_presence: false, ..client.clone() };
        let pending = host.version_changes(setting_entries::changes(&client, &offline), 102, "client").unwrap();
        let group = GroupSettings { entries: host.clone(), pending, ..GroupSettings::default() };
        let restored: GroupSettings = serde_json::from_value(json!(group)).unwrap();
        let host_edit = Settings { theme: "dark".into(), ..client.clone() };
        let theme = host.version_changes(setting_entries::changes(&client, &host_edit), 103, "host").unwrap();
        host.merge_versioned(&theme).unwrap();
        host.merge_versioned(&restored.pending).unwrap();
        host.apply_to(&mut client).unwrap();
        assert!(!client.video_playback_presence);
        assert_eq!(client.theme, "dark");
        let version = host.version("video_playback_presence").unwrap();
        assert_eq!(version.revision, 3);
        assert_eq!(version.writer_device_id, "client");
        assert!(!host.merge_versioned(&enabled).unwrap());
    }

    #[test]
    fn backup_uses_the_effective_settings_and_matching_lan_assets() {
        let dir = tempfile::tempdir().unwrap();
        let app = LanApp::new(dir.path().into(), &dir.path().join("settings.json"));
        let mut runtime = Runtime::new();
        let mut settings = Settings::default();
        settings.work_mins = 41;
        settings.tray_countdown = false;
        settings.video_playback_presence = true;
        settings.sound = "file:bell".into();
        settings.custom_sounds.push(crate::settings::CustomSound {
            id: "bell".into(),
            name: "Bell".into(),
        });
        let key = AssetKey::Sound("bell".into());
        let local = "data:audio/mpeg;base64,bG9jYWw=";
        let synced = "data:audio/mpeg;base64,Z3JvdXA=";
        AssetRef::from_content(key.clone(), local.as_bytes()).unwrap()
            .write_content(dir.path(), local.as_bytes()).unwrap();
        assert_eq!(app.backup_snapshot(&runtime, settings.clone()).unwrap().sounds[0].data_url, local);

        let asset = AssetRef::from_content(key.clone(), synced.as_bytes()).unwrap();
        runtime.role = "client".into();
        runtime.group_id = Uuid::new_v4().to_string();
        runtime.local_config.group = Some(GroupSettings {
            id: runtime.group_id.clone(),
            assets: vec![VersionedAsset { asset: asset.clone(), revision: 2, modified_at_ms: 50 }],
            ..Default::default()
        });
        assert!(app.backup_snapshot(&runtime, settings.clone()).is_err());

        let cache = asset.cache_dir(&app.asset_root(&runtime.group_id)).unwrap();
        asset.write_content(&cache, synced.as_bytes()).unwrap();
        let backup = app.backup_snapshot(&runtime, settings.clone()).unwrap();
        assert_eq!(backup.sounds[0].data_url, synced);
        assert_eq!(serde_json::to_value(&backup.settings).unwrap(), serde_json::to_value(&settings).unwrap());

        std::fs::write(key.path(&cache).unwrap(), local).unwrap();
        assert!(app.backup_snapshot(&runtime, settings).is_err());
    }

    #[cfg(debug_assertions)]
    #[test]
    fn client_state_diagnostics_dedupe_transitions_and_omit_snapshot_text() {
        let mut log = ClientStateLog::default();
        let now = Instant::now();
        assert_eq!(log.fresh_snapshot(true, None, Duration::ZERO), Some("first_fresh_snapshot"));
        assert!(log.start_gap());
        assert!(!log.start_gap());
        assert_eq!(log.fresh_snapshot(false, None, MISSED_SNAPSHOT), Some("snapshot_recovered"));
        assert_eq!(log.fresh_snapshot(false, None, Duration::from_secs(1)), None);
        assert!(log.start_gap());
        let manual = Some(OfflineMode::Manual);
        assert_eq!(log.fresh_snapshot(true, manual, STALE), Some("fresh_snapshot_waiting_for_return"));
        assert_eq!(log.fresh_snapshot(false, manual, Duration::from_secs(1)), None);
        let disconnected = Some(OfflineMode::Disconnected);
        assert_eq!(log.fresh_snapshot(true, disconnected, STALE), Some("fresh_snapshot_for_automatic_return"));
        assert_eq!(log.fresh_snapshot(false, disconnected, Duration::from_secs(1)), None);
        assert!(log.warning_due("fallback_failed", now));
        assert!(!log.warning_due("fallback_failed", now + Duration::from_secs(29)));
        assert!(log.warning_due("return_failed", now));
        assert!(log.warning_due("fallback_failed", now + Duration::from_secs(30)));

        let core = Core::new(Settings::default(), Stats::default());
        let mut update = replica_from(&core);
        update.group_id = "private-group".into();
        update.snapshot.label = "private-message".into();
        update.snapshot.phase = "working";
        update.snapshot.work_secs = 12;
        update.snapshot.next_break_in = 49;
        assert_eq!(state_log_line("offline_fallback", "snapshot_timeout", Duration::from_millis(6_025), Some(&update)),
            "lan state: offline_fallback reason=snapshot_timeout elapsed_ms=6025 epoch=2 revision=15 cycle=4 phase=working work_secs=12 next_break_secs=49 rest_remaining_secs=0");
    }

    fn replica_from(core: &Core) -> Update {
        Update {
            group_id: "test".into(), host_epoch: 2, revision: 15, config_revision: 1,
            server_time_ms: 12_000, snapshot: core.snapshot(), cadence: Some(core.offline_cadence()),
            prebreak: false, cycle_id: 4, peer_sound: false, incomplete: false, occurrences: vec![], sequence: 0,
        }
    }

    #[test]
    fn client_countdown_keeps_moving_during_a_short_snapshot_gap() {
        let mut runtime = Runtime::new();
        runtime.role = "client".into();
        runtime.last_snapshot = Instant::now() - Duration::from_secs(3);
        runtime.received = Some(SnapshotReceipt { session: Uuid::new_v4(), at: runtime.last_snapshot });
        let mut status = lan::Lan::new(std::env::temp_dir().join(uuid::Uuid::new_v4().to_string())).status();
        status.role = "client".into();
        status.online = true;
        status.connection = "connected";
        let core = Core::new(Settings::default(), Stats::default());
        runtime.replica = Some(replica_from(&core));
        let mut snap = core.snapshot();
        let before = snap.next_break_in;
        decorate(&runtime, &mut snap, &status, "en");
        assert_eq!(snap.next_break_in, before - 3);
        assert_eq!(snap.phase, "working");
        assert!(snap.brk.is_none());
        assert_eq!(runtime.replica.as_ref().unwrap().snapshot.next_break_in, before);
        runtime.received = None;
        status.online = false;
        status.connection = "reconnecting";
        let mut disconnected = core.snapshot();
        decorate(&runtime, &mut disconnected, &status, "en");
        assert_eq!(disconnected.next_break_in, before - 3);
        assert_eq!(disconnected.sync.unwrap().connection, "reconnecting");
        runtime.one_way_delay = Duration::from_millis(250);
        assert_eq!(runtime.projection_age(runtime.last_snapshot + Duration::from_millis(800)).as_secs(), 1);
    }

    #[test]
    fn offline_handoff_waits_for_six_seconds_and_never_adopts_shared_stats() {
        let mut runtime = Runtime::new();
        let mut core = Core::new(Settings::default(), Stats::default());
        core.settings.work_mins = 29;
        core.e.work_secs = 87;
        core.stats.on_date("2026-11-30".to_string()).screen_secs = 87;
        runtime.role = "client".into();
        let received = runtime.last_snapshot;
        assert!(!runtime.should_fall_back(received + STALE + Duration::from_secs(2)));
        runtime.group_id = "test".into();
        assert!(runtime.should_fall_back(received + STALE)); // An established group may have no cached snapshot.
        runtime.replica = Some(replica_from(&core));
        runtime.received = None; // explicit transport disconnect retains the last authority sample
        assert!(!runtime.should_fall_back(received + STALE - Duration::from_millis(1)));
        let boundary = received + STALE;
        assert!(runtime.should_fall_back(boundary));
        let mut prior = Stats::default();
        prior.on_date("2026-11-29".to_string()).screen_secs = 5;
        let offline = runtime.offline_core(core.settings.clone(), prior, boundary);
        assert_eq!(offline.settings.work_mins, 29);
        assert_eq!(offline.e.work_secs, 87);
        assert_eq!(offline.stats.days.len(), 1);
        assert_eq!(offline.stats.days["2026-11-29"].screen_secs, 5);
        runtime.temporary = Some(OfflineMode::Manual);
        runtime.received = Some(SnapshotReceipt { session: Uuid::new_v4(), at: Instant::now() });
        assert!(!runtime.should_fall_back(boundary));
        assert!(!runtime.active_client());
        assert!(!runtime.accepts_offline_action(&offline, Some(20), None));
        assert!(!runtime.accepts_offline_action(&offline, None, Some(25)));
        assert!(runtime.accepts_offline_action(&offline, None, None));
    }

    #[test]
    fn automatic_return_requires_current_snapshot_session_and_shared_settings() {
        let mut runtime = Runtime::new();
        runtime.role = "client".into();
        runtime.group_id = "test".into();
        let core = Core::new(Settings::default(), Stats::default());
        let receipt = SnapshotReceipt { session: Uuid::new_v4(), at: Instant::now() };
        let active = Some(receipt.session);
        let other = Some(Uuid::new_v4());
        let now = receipt.at;
        let mut snapshot = replica_from(&core);
        runtime.replica = Some(snapshot.clone());
        assert!(!runtime.accepts_snapshot(&snapshot, receipt, active, now));
        snapshot.revision += 1;
        assert!(!runtime.accepts_snapshot(&snapshot, receipt, other, now));
        assert!(!runtime.accepts_snapshot(&snapshot, receipt, active, now + STALE));
        let mut wrong_group = snapshot.clone();
        wrong_group.group_id = "other".into();
        assert!(!runtime.accepts_snapshot(&wrong_group, receipt, active, now));
        assert!(runtime.accepts_snapshot(&snapshot, receipt, active, now));

        runtime.temporary = Some(OfflineMode::Disconnected);
        runtime.replica = Some(snapshot.clone());
        runtime.shared_config = Some(ConfigSnapshot {
            group_id: snapshot.group_id.clone(),
            host_epoch: snapshot.host_epoch,
            revision: snapshot.config_revision - 1,
            entries: SettingEntries::from_settings(&core.settings, 0, 0),
            assets: Vec::new(),
        });
        assert!(!runtime.can_return(OfflineMode::Disconnected, active, now));
        runtime.received = Some(receipt);
        assert!(!runtime.can_return(OfflineMode::Disconnected, active, now));
        runtime.shared_config.as_mut().unwrap().revision = snapshot.config_revision;
        assert!(!runtime.can_return(OfflineMode::Disconnected, active, now));
        runtime.config_session.session = active;
        runtime.config_session.ready_revision = Some(snapshot.config_revision);
        assert!(!runtime.can_return(OfflineMode::Disconnected, other, now));
        assert!(!runtime.can_return(OfflineMode::Disconnected, active, now + STALE));
        assert!(runtime.can_return(OfflineMode::Disconnected, active, now));
        assert!(!runtime.can_return(OfflineMode::Manual, active, now));

        runtime.temporary = Some(OfflineMode::Manual);
        assert!(!runtime.can_return(OfflineMode::Disconnected, active, now));
        assert!(runtime.can_return(OfflineMode::Manual, active, now));
    }

    #[test]
    fn a_replacement_connection_starts_its_own_settings_exchange_and_acknowledgements() {
        let mut runtime = Runtime::new();
        let first = Uuid::new_v4();
        let replacement = Uuid::new_v4();
        runtime.begin_config_session(first);
        runtime.config_session.received = true;
        runtime.config_session.ready_revision = Some(8);
        runtime.config_session.sending = true;
        runtime.config_session.retry_at = Some(Instant::now() + STALE);
        let (old, old_reply) = mpsc::sync_channel(1);
        let (new, new_reply) = mpsc::sync_channel(1);
        runtime.pending.insert("old".into(), PendingReply { session: first, sender: old });
        runtime.pending.insert("new".into(), PendingReply { session: replacement, sender: new });

        runtime.begin_config_session(replacement);
        assert!(!runtime.config_session.received);
        assert!(runtime.config_session.ready_revision.is_none());
        assert!(!runtime.config_session.sending);
        assert!(runtime.config_session.retry_at.is_none());
        assert!(runtime.take_reply("new", first).is_none());

        runtime.config_session.received = true;
        runtime.disconnect_client_session(Some(first));
        assert!(matches!(old_reply.try_recv(), Err(mpsc::TryRecvError::Disconnected)));
        assert_eq!(runtime.config_session.session, Some(replacement));
        assert!(runtime.config_session.received);
        let reply = runtime.take_reply("new", replacement).unwrap();
        let result = ActionResult { request_id: "new".into(), error: None, tray_receipt: None };
        reply.sender.send(result).unwrap_or_else(|_| panic!("replacement request lost its receiver"));
        assert_eq!(new_reply.try_recv().unwrap().request_id, "new");
    }

    #[test]
    fn saved_card_retries_are_scoped_to_the_originating_device() {
        let mut group = new_authority("test".into(), &Settings::default());
        let legacy = json!({"request_id": "legacy", "error": null});
        let legacy = serde_json::from_value(legacy).unwrap();
        group.actions.push_back(legacy);
        let reply = |cycle_id| ActionResult {
            request_id: "same-id".into(),
            error: None,
            tray_receipt: Some(TrayActionReceipt {
                epoch: 1, cycle_id, break_id: None,
                target: TrayActionTarget { phase: "working".into(), next_kind: None },
            }),
        };
        group.remember_action("mac-client", &reply(4));
        assert!(group.action_result("windows-client", "same-id").is_none());
        group.remember_action("windows-client", &reply(5));
        let restored: Authority = serde_json::from_value(json!(group)).unwrap();
        assert!(restored.action_result("mac-client", "legacy").is_none());
        assert_eq!(restored.action_result("mac-client", "same-id").unwrap().tray_receipt.unwrap().cycle_id, 4);
        assert_eq!(restored.action_result("windows-client", "same-id").unwrap().tray_receipt.unwrap().cycle_id, 5);
    }

    #[test]
    fn css_asset_follows_latest_save_even_for_identical_display_names() {
        let settings = Settings { break_css: "theme.css".into(), ..Settings::default() };
        let initial = SettingEntries::from_settings(&settings, 1, 100);
        let update = |entries: &SettingEntries, millis, writer| {
            entries.version_changes(BTreeMap::from([(CSS_SETTING_KEY.into(), json!("theme.css"))]), millis, writer).unwrap()
        };
        let asset = |css: &[u8]| AssetEdit {
            key: AssetKey::Css,
            content: Some(AssetRef::from_content(AssetKey::Css, css).unwrap()),
        };
        let old_file = asset(b".title { color: red; }");
        let new_file = asset(b".title { color: blue; }");
        assert_ne!(old_file.content.as_ref().unwrap().sha256, new_file.content.as_ref().unwrap().sha256);

        let mut old = initial.clone();
        for millis in [180, 190, 200] {
            let saved = update(&old, millis, "offline-mac");
            old.merge_versioned(&saved).unwrap();
        }
        let old_update = update(&old, 210, "offline-mac");
        old.merge_versioned(&old_update).unwrap();
        let mut authority = GroupSettings { entries: old.clone(), ..Default::default() };
        authority.set_asset(&old_file, old.version(CSS_SETTING_KEY).unwrap());

        let latest = update(&initial, 300, "windows");
        let version = authority.entries.winning_version(&latest, CSS_SETTING_KEY).unwrap();
        assert!(version.revision < old.version(CSS_SETTING_KEY).unwrap().revision);
        assert!(authority.entries.merge_versioned(&latest).unwrap());
        authority.set_asset(&new_file, version);
        assert!(authority.entries.winning_version(&old_update, CSS_SETTING_KEY).is_none());
        assert!(!authority.entries.merge_versioned(&old_update).unwrap());

        let mut offline = GroupSettings {
            entries: old, assets: Vec::new(), pending: old_update,
            pending_assets: vec![old_file], ..Default::default()
        };
        let snapshot = ConfigSnapshot {
            group_id: "test".into(), host_epoch: 1, revision: 5,
            entries: authority.entries, assets: authority.assets,
        };
        offline.reconcile(&snapshot).unwrap();
        assert!(offline.pending.is_empty());
        assert!(offline.pending_assets.is_empty());
        assert_eq!(&offline.assets[0].asset, new_file.content.as_ref().unwrap());
        let mut rejoined = Settings::default();
        offline.entries.apply_to(&mut rejoined).unwrap();
        assert_eq!(rejoined.break_css, "theme.css");
    }

    #[test]
    fn hosts_can_create_a_group_without_manual_network_fields() {
        let request: Control = serde_json::from_value(json!({"op": "host"})).unwrap();
        assert!(matches!(request, Control::Host { device_name: None, ip: None, port: None }));
        let request: Control = serde_json::from_value(json!({
            "op": "host", "device_name": "Study Mac", "ip": "192.168.1.10", "port": 17687,
        })).unwrap();
        assert!(matches!(request, Control::Host { device_name: Some(name), ip: Some(ip), port: Some(17687) }
            if name == "Study Mac" && ip == "192.168.1.10"));
    }

    #[test]
    fn jittery_device_reports_still_allow_a_shared_natural_break() {
        let settings = Settings { work_mins: 50, idle_reset_mins: 5, ..Default::default() };
        let mut core = Core::new(settings, Stats::default());
        core.e.work_secs = 9 * 60 + 1;
        let mut client = Runtime::new();
        let mut host = Runtime::new();
        let session = Uuid::new_v4();
        let idle = DeviceStatus { presence: Presence::Idle, protection: None };
        client.activity = idle;
        let start = Instant::now();

        // Both tickers run once a second. Sample on the host just before this
        // frame's report arrives, with up to 40 ms of scheduling jitter.
        for frame in 0..=310 {
            let delay = [10, 0, 0, 40, 0, 0][frame as usize % 6];
            let now = start + Duration::from_millis(frame * 1000 + delay);
            let peer = host.fresh_client(Some(session), now, MISSED_DEVICE_STATUS).unwrap_or_default();
            let (sample, _, _) = host.clock.sample(now, idle, [peer]);
            core.tick_group(sample, None, frame as i64, 1);
            client.report_device_status(frame, now, |activity| {
                host.clients.entry(session).or_default().accept_activity(now, activity);
                true
            });
        }
        // Four minutes after returning, no work from before the absence remains.
        for second in 311..=550 {
            core.tick_group(Some(0), None, second, 1);
        }
        assert_eq!(core.snapshot().next_break_in, 46 * 60);
        assert_eq!(core.stats.days.values().map(|day| day.natural_breaks).sum::<u32>(), 1);
    }

    #[test]
    fn device_reports_retry_failures_and_send_changes_without_waiting() {
        let mut client = Runtime::new();
        let start = Instant::now();
        let mut reports = Vec::new();
        for (frame, millis, presence, protection, ok) in [
            (1, 0, Presence::Active(1), None, true),
            (2, 990, Presence::Active(2), None, true),
            (3, 1990, Presence::Active(3), None, true),
            (4, 3000, Presence::Idle, None, true),
            (5, 4000, Presence::Idle, Some(Protection::Focus), true),
            (6, 6700, Presence::Idle, Some(Protection::Focus), false),
            (7, 7000, Presence::Idle, Some(Protection::Focus), true),
            (8, 8000, Presence::Idle, Some(Protection::Focus), true),
        ] {
            client.activity = DeviceStatus { presence, protection };
            client.report_device_status(frame, start + Duration::from_millis(millis), |_| {
                reports.push(frame);
                ok
            });
        }
        assert_eq!(reports, [1, 3, 4, 5, 6, 7]);
    }

    #[test]
    fn a_missing_client_does_not_interrupt_the_group_and_recovery_uses_a_ready_session() {
        let mut runtime = Runtime::new();
        runtime.role = "host".into();
        runtime.group = Some(new_authority("test".into(), &Settings::default()));
        let now = Instant::now();
        let offline = Uuid::new_v4();
        let online = Uuid::new_v4();
        let device = |id: Uuid, session: Option<Uuid>| lan::MemberStatus {
            peer: lan::Peer { device_id: id.to_string(), name: "Test device".into() },
            online: session.is_some(),
            last_sync: None,
            session,
        };
        let mut status = lan::Lan::new(std::env::temp_dir().join(Uuid::new_v4().to_string())).status();
        status.role = "host".into();
        status.members = vec![device(offline, None), device(online, Some(online))];
        assert!(runtime.host_gap(&status, now));
        let activity = DeviceStatus { presence: Presence::Active(1), protection: None };
        runtime.clients.entry(online).or_default().activity = Some((now, activity));
        runtime.last_peer_status = Some(now);
        assert!(!runtime.host_gap(&status, now));
        let peers: Vec<_> = runtime.member_activity(&status, now).map(|(_, activity)| activity).collect();
        let (sample, protection, incomplete) = runtime.clock.sample(now, DeviceStatus::default(), peers.iter().copied());
        assert_eq!(sample, Some(1));
        assert!(protection.is_none());
        assert!(incomplete);
        let wire_view = json!(runtime.sync_view(&status));
        let view: SyncView = serde_json::from_value(wire_view).unwrap();
        assert_eq!((view.devices, view.total_devices), (2, 3));
        assert!(view.members.iter().all(|member| member.session.is_none()));
        assert!(!runtime.should_fall_back(now + STALE - Duration::from_millis(1)));
        assert!(runtime.should_fall_back(now + STALE));

        runtime.temporary = Some(OfflineMode::Disconnected);
        let rejoined = now + STALE;
        let revision = runtime.config_revision();
        runtime.clients.get_mut(&online).unwrap().activity = Some((rejoined, activity));
        runtime.clients.entry(offline).or_default().ready_config = revision;
        assert!(!runtime.can_host_return(&status, rejoined));
        runtime.clients.get_mut(&online).unwrap().ready_config = revision;
        assert!(runtime.can_host_return(&status, rejoined));
        assert!(!runtime.can_host_return(&status, rejoined + STALE));
    }

    #[test]
    fn only_the_most_recent_active_device_gets_the_shared_sound() {
        let mut runtime = Runtime::new();
        let active = |idle| DeviceStatus { presence: Presence::Active(idle), protection: None };
        let first = Uuid::new_v4();
        let second = Uuid::new_v4();
        runtime.activity = active(5);
        let peers = [(Some(first), active(3)), (Some(second), active(1)), (None, DeviceStatus::default())];
        assert_eq!(runtime.sound_recipient(peers.into_iter()), Some(second));
        runtime.activity = active(1);
        assert_eq!(runtime.sound_recipient(peers.into_iter()), None);
    }

    #[test]
    fn handoff_counts_observed_local_activity_without_inventing_input() {
        let mut runtime = Runtime::new();
        runtime.role = "client".into();
        let mut core = Core::new(Settings::default(), Stats::default());
        core.e.work_secs = 42;
        runtime.replica = Some(replica_from(&core));
        let receipt = runtime.last_snapshot;
        runtime.activity.presence = Presence::Active(0);
        runtime.observe_local_activity(receipt); // Already represented by the snapshot.
        runtime.observe_local_activity(receipt + Duration::from_secs(1));
        runtime.activity.protection = Some(Protection::Call);
        runtime.observe_local_activity(receipt + Duration::from_secs(2));
        runtime.activity = DeviceStatus { presence: Presence::Idle, protection: None };
        runtime.observe_local_activity(receipt + Duration::from_secs(3));
        let joined = runtime.offline_core(core.settings.clone(), Stats::default(), receipt + STALE);
        assert_eq!(joined.e.work_secs, 43);
        assert_eq!(core.e.work_secs, 42);
        assert!(joined.stats.days.is_empty());
    }

    #[test]
    fn offline_checkpoint_preserves_identity_progress_and_recovery_mode() {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let app = LanApp::new(dir.clone(), &dir.join("settings.json"));
        let mut runtime = Runtime::new();
        runtime.role = "client".into();
        runtime.group_id = "test".into();
        let mut core = Core::new(Settings::default(), Stats::default());
        core.e.work_secs = 19;
        runtime.replica = Some(replica_from(&core));
        core.e.work_secs = 28;
        app.save_client(&runtime, &core, Some(OfflineMode::Disconnected)).unwrap();
        let path = app.group_path("test", "client-progress-v1.json");
        let mut legacy: Value = lan_state::read(&path).unwrap();
        legacy["offline"].as_object_mut().unwrap().remove("mode");
        let old: ClientCheckpoint = serde_json::from_value(legacy).unwrap();
        assert_eq!(old.offline.unwrap().mode, OfflineMode::Manual);
        let cache: ClientCheckpoint = lan_state::read(&path).unwrap();
        assert_eq!(cache.group_id, "test");
        assert_eq!(cache.latest.unwrap().snapshot.work_secs, 19);
        let offline = cache.offline.unwrap();
        assert_eq!(offline.mode, OfflineMode::Disconnected);
        assert_eq!(offline.snapshot.work_secs, 28);
        assert!(!offline.inherited_break);
        app.save_client(&runtime, &core, None).unwrap();
        assert!(lan_state::read::<ClientCheckpoint>(&path).unwrap().offline.is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn host_checkpoint_is_ignored_after_authoritative_return_is_saved() {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let app = LanApp::new(dir.clone(), &dir.join("settings.json"));
        let mut runtime = Runtime::new();
        runtime.role = "host".into();
        runtime.group_id = uuid::Uuid::new_v4().to_string();
        let mut core = Core::new(Settings::default(), Stats::default());
        core.e.work_secs = 107;
        runtime.group = Some(new_authority(runtime.group_id.clone(), &core.settings));
        app.save_client(&runtime, &core, Some(OfflineMode::Disconnected)).unwrap();
        let path = app.progress_path(&runtime.role, &runtime.group_id);
        let cache = lan_state::read::<ClientCheckpoint>(&path).unwrap();
        let mut authority = runtime.group.unwrap();
        assert_eq!(cache.into_host_offline(&authority).unwrap().snapshot.work_secs, 107);

        authority.cycle_id += 1;
        let cache = lan_state::read::<ClientCheckpoint>(&path).unwrap();
        assert!(cache.into_host_offline(&authority).is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn locally_saved_settings_survive_restart_and_merge_on_reconnect() {
        let dir = std::env::temp_dir().join(Uuid::new_v4().to_string());
        let path = dir.join("settings.json");
        let mut initial = Settings::default();
        initial.work_mins = 20;
        let host = new_authority(Uuid::new_v4().to_string(), &initial);
        let original = ConfigSnapshot::from(&host);
        let mut local = initial.clone();
        local.work_mins = 25;
        let writer = Uuid::new_v4().to_string();
        let changed = original.entries.version_changes(setting_entries::changes(&initial, &local), 35, &writer).unwrap();
        let mut group = GroupSettings { id: host.group_id, entries: original.entries.clone(), pending: changed.clone(), ..Default::default() };
        group.entries.merge_versioned(&changed).unwrap();
        let config = LocalConfig { group: Some(group), ..Default::default() };
        lan_state::write(&path, &SettingsFile { settings: &local, config: &config }).unwrap();

        let mut restored = Settings::load(&path);
        assert_eq!(restored.work_mins, 25);
        let mut group = lan_state::read::<SettingsFileMetadata>(&path).unwrap().config.group.unwrap();
        assert_eq!(group.pending.version("work_mins"), changed.version("work_mins"));
        let mut incoming = original;
        let mut host_settings = initial.clone();
        host_settings.break_secs = 123;
        let unrelated = incoming.entries.version_changes(setting_entries::changes(&initial, &host_settings), 36, "host").unwrap();
        incoming.entries.merge_versioned(&unrelated).unwrap();
        group.reconcile(&incoming).unwrap();
        group.entries.apply_to(&mut restored).unwrap();
        assert_eq!((restored.work_mins, restored.break_secs), (25, 123));
        assert_eq!(group.pending.version("work_mins"), changed.version("work_mins"));

        incoming.entries.merge_versioned(&changed).unwrap();
        group.reconcile(&incoming).unwrap();
        assert!(group.pending.is_empty());
        assert_eq!(group.entries.version("work_mins"), changed.version("work_mins"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn projections_stop_at_authoritative_phase_boundaries() {
        let mut core = Core::new(Settings::default(), Stats::default());
        core.start_focus_for(Some(25));
        let mut work = core.snapshot();
        work.next_break_in = 2;
        let focus_left = work.focus.as_ref().unwrap().secs_left;
        project_countdown(&mut work, 5, 12_000, "en");
        assert_eq!((work.phase, work.next_break_in), ("working", 0));
        assert_eq!(work.focus.as_ref().unwrap().secs_left, focus_left - 2);
        core.take_break_now(Some(1));
        let mut rest = core.snapshot();
        let brk = rest.brk.as_mut().unwrap();
        brk.elapsed_secs = brk.total_secs - 2;
        let flags = (rest.can_end, rest.can_skip);
        project_countdown(&mut rest, 5, 12_000, "en");
        assert_eq!(rest.brk.unwrap().remaining(), 0);
        assert_eq!((rest.phase, rest.can_end, rest.can_skip), ("break", flags.0, flags.1));
        let mut paused = work;
        paused.phase = "paused";
        paused.paused_until = Some(42);
        project_countdown(&mut paused, 4, 12_000, "en");
        assert_eq!(paused.label, "Paused — resumes in 26s");
        assert_eq!(paused.phase, "paused");
    }

    fn heads_up_fixture() -> (Authority, Core) {
        let mut settings = Settings::default();
        settings.work_mins = 2;
        settings.prebreak_enabled = true;
        settings.prebreak_secs = 60;
        settings.wait_while_typing = false;
        settings.skip_difficulty = "balanced".into();
        settings.office_hours.enabled = false;
        settings.planned.clear();
        (
            new_authority("test".into(), &settings),
            Core::new(settings, Stats::default()),
        )
    }

    #[test]
    fn scheduled_start_requires_a_current_warning_and_valid_card_target() {
        let (mut group, mut core) = heads_up_fixture();
        let mut request = ActionRequest {
            request_id: "warned-break".into(),
            host_epoch: group.host_epoch,
            cycle_id: group.cycle_id,
            break_id: None,
            occurrence_id: None,
            name: "start_now".into(),
            arg: None,
            tray_target: Some((&core.snapshot()).into()),
        };
        assert!(validate_action(&group, &core, &request).is_err());
        for second in 1..=65 {
            group.update_prebreak(&core.tick_group(Some(0), None, second, 1));
        }
        assert_eq!(core.snapshot().next_break_in, 55);
        assert_eq!(validate_action(&group, &core, &request), Ok(()));
        request.cycle_id += 1;
        assert_eq!(validate_action(&group, &core, &request), Err("State updated"));
        request.cycle_id -= 1;
        request.arg = Some(5);
        assert!(validate_action(&group, &core, &request).is_err());
        request.arg = None;
        group.update_prebreak(&crate::timer_action_on(&mut core, "extend_break_countdown", Some(1)));
        assert_eq!(core.snapshot().next_break_in, 115);
        assert!(!group.prebreak_visible);
        assert_eq!(validate_action(&group, &core, &request), Err("State updated"));
    }

    #[test]
    fn short_snooze_closes_the_authoritative_heads_up_until_the_next_break() {
        let (mut group, mut core) = heads_up_fixture();
        for time in 1..=60 {
            let effects = core.tick_group(Some(0), None, time, 1);
            group.update_prebreak(&effects);
        }
        assert!(group.prebreak_visible);

        let effects = core.snooze(1);
        group.update_prebreak(&effects);
        assert!(
            !group.prebreak_visible,
            "postponing must close the client's card"
        );
        for time in 61..120 {
            let effects = core.tick_group(Some(0), None, time, 1);
            group.update_prebreak(&effects);
            assert!(!group.prebreak_visible, "new snapshots must not reopen it");
            assert!(core.e.brk.is_none());
        }
        let effects = core.tick_group(Some(0), None, 120, 1);
        group.update_prebreak(&effects);
        assert!(core.e.brk.is_some());
        assert!(!group.prebreak_visible);
    }

    #[test]
    fn heads_up_restores_after_pause_and_stays_visible_while_waiting_for_typing() {
        let (mut group, mut core) = heads_up_fixture();
        core.e.work_secs = 59;
        assert!(group.update_prebreak(&core.tick_group(Some(0), None, 60, 1)));
        assert!(group.prebreak_visible);

        assert!(group.update_prebreak(&core.pause(None)));
        assert!(!group.prebreak_visible);
        core.resume();
        assert!(group.update_prebreak(&core.tick_group(Some(0), None, 61, 1)));
        assert!(group.prebreak_visible);

        core.settings.wait_while_typing = true;
        core.e.work_secs = 119;
        assert!(!group.update_prebreak(&core.tick_group(Some(0), None, 120, 1)));
        assert_eq!(core.snapshot().next_break_in, 0);
        assert!(group.prebreak_visible);

        let mut checkpoint = serde_json::to_value(&group).unwrap();
        assert!(serde_json::from_value::<Authority>(checkpoint.clone()).unwrap().prebreak_visible);
        checkpoint.as_object_mut().unwrap().remove("prebreak_visible");
        assert!(!serde_json::from_value::<Authority>(checkpoint).unwrap().prebreak_visible);

        assert!(group.update_prebreak(&core.tick_group(Some(2), None, 121, 1)));
        assert!(core.e.brk.is_some());
        assert!(!group.prebreak_visible);
    }

    #[test]
    fn an_already_protected_break_requests_one_notification() {
        let mut runtime = Runtime::new();
        let mut core = Core::new(Settings::default(), Stats::default());
        core.take_break_now(Some(1));
        let mut effects = Vec::new();

        let requests: Vec<_> = (0..3)
            .map(|_| runtime.update_break_overlay(Some(7), core.e.brk.as_ref(), true, false, true, &mut effects))
            .collect();
        assert_eq!(requests, vec![true, false, false]);
        assert!(effects.is_empty());
        assert!(runtime.shown.is_none());
    }

    #[test]
    fn rejoining_the_same_break_keeps_the_inherited_overlay_deadline() {
        let mut core = Core::new(Settings::default(), Stats::default());
        core.take_break_now(Some(1));
        let brk = core.e.brk.as_ref();
        for role in ["host", "client"] {
            let mut runtime = Runtime::new();
            runtime.role = role.into();
            runtime.temporary = Some(OfflineMode::Disconnected);
            let now = Instant::now();
            let deadline = now + Duration::from_secs(30);
            runtime.shown = Some((7, deadline));
            runtime.sample_local_activity(Some((false, false)), Some(0), false, None, now);
            assert!(matches!(runtime.peer_device_status().presence, Presence::Excluded));
            assert!(runtime.observed_active.is_empty());

            // The same ticker frame resumes sharing and presents the fresh snapshot.
            runtime.temporary = None;
            let presentable = runtime.activity.can_present();
            let mut effects = Vec::new();
            runtime.update_break_overlay(Some(7), brk, presentable, false, false, &mut effects);
            assert!(effects.is_empty(), "{role} closed or reopened the retained overlay");
            assert_eq!(runtime.shown, Some((7, deadline)));

            // A later authority snapshot can outlast the retained local deadline.
            runtime.shown = Some((7, now - Duration::from_millis(1)));
            runtime.update_break_overlay(Some(7), brk, presentable, false, false, &mut effects);
            runtime.update_break_overlay(Some(7), brk, presentable, false, false, &mut effects);
            assert!(matches!(effects.as_slice(), [Effect::EndBreak { delay_ms: 0 }]));
            assert!(runtime.shown.is_none());
        }
    }

    #[test]
    fn rejoining_on_a_locked_screen_drops_the_inherited_overlay() {
        let mut runtime = Runtime::new();
        runtime.role = "client".into();
        runtime.temporary = Some(OfflineMode::Disconnected);
        let now = Instant::now();
        runtime.shown = Some((7, now + Duration::from_secs(30)));
        runtime.sample_local_activity(Some((true, false)), Some(0), false, None, now);
        assert!(matches!(runtime.peer_device_status().presence, Presence::Excluded));
        runtime.temporary = None;
        assert!(matches!(runtime.peer_device_status().presence, Presence::Locked));

        let mut core = Core::new(Settings::default(), Stats::default());
        core.take_break_now(Some(1));
        let mut effects = Vec::new();
        let presentable = runtime.activity.can_present();
        runtime.update_break_overlay(Some(7), core.e.brk.as_ref(), presentable, false, false, &mut effects);
        assert!(matches!(effects.as_slice(), [Effect::EndBreak { delay_ms: 0 }]));
        assert!(runtime.shown.is_none());
    }

    #[test]
    fn protection_closes_an_existing_overlay_and_notifies_once() {
        let mut runtime = Runtime::new();
        let mut core = Core::new(Settings::default(), Stats::default());
        core.take_break_now(Some(1));
        let brk = core.e.brk.as_ref();
        let mut effects = Vec::new();

        assert!(!runtime.update_break_overlay(Some(7), brk, true, false, false, &mut effects));
        assert!(matches!(effects.as_slice(), [Effect::StartBreak]));
        effects.clear();
        assert!(runtime.update_break_overlay(Some(7), brk, true, false, true, &mut effects));
        assert!(matches!(effects.as_slice(), [Effect::EndBreak { delay_ms: 0 }]));
        effects.clear();
        assert!(!runtime.update_break_overlay(Some(7), brk, true, false, true, &mut effects));
        assert!(effects.is_empty());
    }

    #[test]
    fn screen_controls_apply_only_to_the_live_matching_group_break() {
        let settings = Settings::default();
        let mut core = Core::new(settings.clone(), Stats::default());
        core.take_break_now(None);
        let mut g = new_authority("group-a".into(), &settings);
        g.host_epoch = 3;
        g.revision = 35;
        g.break_id = Some(7);
        g.engine = core.e;
        let mut runtime = Runtime::new();
        runtime.role = "host".into();
        runtime.group_id = g.group_id.clone();
        runtime.group = Some(g);
        let cmd = runtime
            .break_control(lan::BreakScreenAction::LockScreen)
            .unwrap();
        assert!(runtime.accepts_screen_control(&cmd));
        let mut stale = cmd.clone();
        stale.break_id += 1;
        assert!(!runtime.accepts_screen_control(&stale));
        stale = cmd.clone();
        stale.host_epoch -= 1;
        assert!(!runtime.accepts_screen_control(&stale));
        stale = cmd.clone();
        stale.group_id = "other-group".into();
        assert!(!runtime.accepts_screen_control(&stale));
        stale = cmd.clone();
        stale.revision = 5;
        assert!(!runtime.accepts_screen_control(&stale));
        runtime.participating = false;
        assert!(!runtime.accepts_screen_control(&cmd));
        runtime.participating = true;
        runtime.temporary = Some(OfflineMode::Manual);
        assert!(!runtime.accepts_screen_control(&cmd));
        runtime.temporary = None;
        runtime.group.as_mut().unwrap().engine.brk = None;
        assert!(!runtime.accepts_screen_control(&cmd));
    }

    #[test]
    fn stale_break_action_cannot_skip_the_upcoming_cycle() {
        let settings = Settings::default();
        let core = Core::new(settings.clone(), Stats::default());
        let group = new_authority("test".into(), &settings);
        let request = ActionRequest {
            request_id: "previous-break".into(),
            host_epoch: group.host_epoch,
            cycle_id: group.cycle_id,
            break_id: Some(36),
            occurrence_id: None,
            name: "skip".into(),
            arg: None,
            tray_target: None,
        };
        assert_eq!(
            validate_action(&group, &core, &request),
            Err("State updated")
        );
    }

    #[test]
    fn tray_extension_checks_target_and_preserves_legacy_action_receipts() {
        let settings = Settings::default();
        let mut core = Core::new(settings.clone(), Stats::default());
        let group = new_authority("test".into(), &settings);
        let mut request = ActionRequest {
            request_id: "extend".into(),
            host_epoch: group.host_epoch,
            cycle_id: group.cycle_id,
            break_id: None,
            occurrence_id: None,
            name: "extend_break_countdown".into(),
            arg: Some(5),
            tray_target: Some((&core.snapshot()).into()),
        };
        assert_eq!(validate_action(&group, &core, &request), Ok(()));
        request.cycle_id += 1;
        assert_eq!(validate_action(&group, &core, &request), Err("State updated"));
        request.cycle_id -= 1;
        request.arg = Some(10);
        assert_eq!(validate_action(&group, &core, &request), Err("Invalid timer action"));
        request.arg = Some(5);
        core.pause(Some(30));
        assert_eq!(validate_action(&group, &core, &request), Err("State updated"));
        request.tray_target = Some((&core.snapshot()).into());
        assert_eq!(validate_action(&group, &core, &request), Err("The next break cannot be postponed now"));

        let legacy_request: ActionRequest = serde_json::from_value(json!({
            "request_id": "legacy", "host_epoch": group.host_epoch, "cycle_id": 0,
            "name": "toggle_focus"
        })).unwrap();
        assert_eq!(validate_action(&group, &core, &legacy_request), Ok(()));
        let legacy_reply: ActionResult = serde_json::from_value(json!({
            "request_id": "legacy", "error": null
        })).unwrap();
        assert!(legacy_reply.tray_receipt.is_none());
    }

    #[test]
    fn tray_controls_reject_unavailable_actions_in_local_and_shared_state() {
        let settings = Settings::default();
        let mut core = Core::new(settings.clone(), Stats::default());
        let check = |core: &Core, name: &str, arg, expected| {
            let mut group = new_authority("test".into(), &settings);
            group.break_id = core.e.brk.as_ref().map(|_| 36);
            let request = ActionRequest {
                request_id: "tray-control".into(),
                host_epoch: group.host_epoch,
                cycle_id: group.cycle_id,
                break_id: group.break_id,
                occurrence_id: None,
                name: name.into(),
                arg,
                tray_target: Some((&core.snapshot()).into()),
            };
            assert_eq!(validate_tray_action(core, name, arg), expected);
            assert_eq!(validate_action(&group, core, &request), expected);
        };

        for duration in [Some(30), Some(60), Some(120), None] {
            check(&core, "pause", duration, Ok(()));
        }
        check(&core, "pause_tomorrow", None, Ok(()));
        check(&core, "pause", Some(5), Err("Invalid timer action"));
        check(&core, "reset_timer", None, Err("Invalid timer action"));
        check(&core, "resume", None, Err("State updated"));
        check(&core, "skip", None, Ok(()));
        core.settings.skip_difficulty = "hardcore".into();
        check(&core, "skip", None, Err("This break cannot be skipped yet"));

        core.pause(Some(30));
        check(&core, "resume", None, Ok(()));
        check(&core, "pause_tomorrow", None, Err("State updated"));
        core.resume();
        core.take_break_now(None);
        for action in ["take_break", "skip", "pause", "pause_tomorrow", "resume"] {
            check(&core, action, None, Err("A break is already running"));
        }
        check(&core, "toggle_focus", None, Ok(()));
    }

    #[test]
    fn tray_request_context_expires_when_the_client_session_is_replaced() {
        let mut runtime = Runtime::new();
        let core = Core::new(Settings::default(), Stats::default());
        runtime.role = "client".into();
        let snapshot = core.snapshot();
        runtime.received = Some(SnapshotReceipt { session: Uuid::new_v4(), at: Instant::now() });
        let old = runtime.tray_context(&core, &snapshot);
        runtime.received = None;
        assert_ne!(runtime.tray_context(&core, &snapshot), old);
        runtime.received = Some(SnapshotReceipt { session: Uuid::new_v4(), at: Instant::now() });
        let current = runtime.tray_context(&core, &snapshot);
        assert_ne!(current, old);
        assert_eq!(current.source, old.source);
        assert_eq!(current.target, old.target);
    }

    #[test]
    fn tray_emergency_exit_requires_a_local_overlay() {
        let mut core = Core::new(Settings::default(), Stats::default());
        core.take_break_now(None);
        let mut runtime = Runtime::new();
        let local = runtime.tray_context(&core, &core.snapshot());
        assert!(runtime.tray_can_close_overlay(&local, || true));
        assert!(!runtime.tray_can_close_overlay(&local, || false));

        runtime.role = "client".into();
        runtime.accepted_tray_replica = true;
        let mut replica = replica_from(&core);
        replica.snapshot.break_id = Some(36);
        runtime.replica = Some(replica);
        let shared = runtime.tray_context(&core, &runtime.tray_snapshot(&core));
        assert!(runtime.tray_can_close_overlay(&shared, || true));
        assert!(!runtime.tray_can_close_overlay(&shared, || false));
        runtime.dismissed_break = shared.break_id;
        assert!(!runtime.tray_can_close_overlay(&shared, || true));

        runtime.temporary = Some(OfflineMode::Disconnected);
        assert!(runtime.tray_can_close_overlay(&local, || true));
        assert!(!runtime.tray_can_close_overlay(&local, || false));
    }

    #[test]
    fn tray_emergency_exit_keeps_the_local_break_target_and_only_notifies_the_observed_session() {
        let mut runtime = Runtime::new();
        runtime.role = "client".into();
        let mut core = Core::new(Settings::default(), Stats::default());
        core.take_break_now(None);
        let mut replica = replica_from(&core);
        replica.snapshot.break_id = Some(36);
        runtime.replica = Some(replica);

        let first = SnapshotReceipt { session: Uuid::new_v4(), at: Instant::now() };
        let replacement = SnapshotReceipt { session: Uuid::new_v4(), at: Instant::now() };
        runtime.received = Some(first);
        let snapshot = runtime.tray_snapshot(&core);
        let old = runtime.tray_context(&core, &snapshot);
        assert!(runtime.can_notify_break_peer(first.session, Some(&old)));
        assert!(!runtime.can_notify_break_peer(replacement.session, Some(&old)));

        runtime.received = None;
        assert!(runtime.tray_context(&core, &snapshot).matches_break(&old));
        assert!(!runtime.can_notify_break_peer(first.session, Some(&old)));

        runtime.received = Some(replacement);
        let current = runtime.tray_context(&core, &snapshot);
        assert!(current.matches_break(&old));
        assert!(!runtime.can_notify_break_peer(replacement.session, Some(&old)));
        assert!(runtime.can_notify_break_peer(replacement.session, Some(&current)));
        let mut next = current.clone();
        next.break_id = Some(37);
        assert!(!next.matches_break(&old));
        next = current.clone();
        next.source = Uuid::new_v4().to_string();
        assert!(!next.matches_break(&old));

        runtime.role = "host".into();
        runtime.clients.entry(first.session).or_default().activity = Some((first.at, DeviceStatus::default()));
        assert!(runtime.can_notify_break_peer(first.session, None));
        assert!(!runtime.can_notify_break_peer(replacement.session, None));
        runtime.clients.remove(&first.session);
        runtime.clients.entry(replacement.session).or_default().activity = Some((replacement.at, DeviceStatus::default()));
        assert!(!runtime.can_notify_break_peer(first.session, None));
        assert!(runtime.can_notify_break_peer(replacement.session, None));
    }

    #[test]
    fn tray_source_and_ready_separate_cached_replica_and_local_authority() {
        let mut runtime = Runtime::new();
        let core = Core::new(Settings::default(), Stats::default());
        runtime.role = "client".into();
        runtime.replica = Some(replica_from(&core));
        assert!(!runtime.tray_ready());
        runtime.accepted_tray_replica = true;
        let shared = runtime.tray_source();
        assert_eq!(runtime.tray_context(&core, &runtime.tray_snapshot(&core)).source, shared);
        assert_ne!(runtime.tray_epoch_source(1), shared);
        runtime.temporary = Some(OfflineMode::Disconnected);
        runtime.tray_source = Uuid::new_v4();
        assert!(runtime.tray_ready());
        let offline = runtime.tray_source();
        assert_ne!(offline, shared);
        runtime.temporary = None;
        runtime.tray_source = Uuid::new_v4();
        assert_ne!(runtime.tray_source(), shared);
        assert_ne!(runtime.tray_source(), offline);
    }

    #[test]
    fn tray_pause_projection_can_reach_zero_without_resuming_work() {
        let mut core = Core::new(Settings::default(), Stats::default());
        core.pause(Some(30));
        let mut snapshot = core.snapshot();
        let original_work = snapshot.next_break_in;
        project_countdown(&mut snapshot, 1_800, 0, "en");
        assert_eq!(snapshot.paused_remaining_secs, Some(0));
        assert_eq!(snapshot.pause_total_secs, Some(1_800));
        assert_eq!(snapshot.phase, "paused");
        assert_eq!(snapshot.next_break_in, original_work);
        assert_eq!(snapshot.can_extend_break, Some(false));
    }

    #[test]
    fn tray_work_projection_disables_extensions_when_due_without_starting_a_break() {
        let mut core = Core::new(Settings::default(), Stats::default());
        core.e.work_secs = core.interval_secs() - 2;
        let mut snapshot = core.snapshot();
        assert_eq!(snapshot.can_extend_break, Some(true));
        project_countdown(&mut snapshot, 1, 0, "en");
        assert_eq!(snapshot.next_break_in, 1);
        assert_eq!(snapshot.can_extend_break, Some(true));
        project_countdown(&mut snapshot, 1, 0, "en");
        assert_eq!(snapshot.next_break_in, 0);
        assert_eq!(snapshot.can_extend_break, Some(false));
        assert_eq!(snapshot.phase, "working");
        assert!(snapshot.brk.is_none());
        assert_eq!(core.snapshot().next_break_in, 2);
    }

    #[test]
    fn unknown_peer_cannot_make_one_minute_idle_into_natural_rest() {
        let mut settings = Settings::default();
        settings.idle_reset_mins = 1;
        let mut core = Core::new(settings, Stats::default());
        core.group_zone = Some("UTC".into());
        core.tick_group(Some(0), None, 1, 1);
        for time in 2..65 {
            core.tick_group(None, None, time, 1);
        }
        assert_eq!(core.e.work_secs, 1);
        core.tick_group(Some(60), None, 65, 1);
        core.tick_group(Some(61), None, 66, 1);
        assert_eq!(core.e.work_secs, 0);
        assert_eq!(
            core.stats
                .days
                .values()
                .map(|d| d.natural_breaks)
                .sum::<u32>(),
            1
        );
    }

    #[test]
    fn shared_report_day_uses_host_snapshot_or_cached_history() {
        let core = Core::new(Settings::default(), Stats::default());
        let mut history: History = serde_json::from_value(json!({
            "group_id": "group", "host_epoch": 1, "revision": 4, "time_zone": "UTC",
            "stats": {"days": {"2026-12-02": {}}}
        })).unwrap();
        assert_eq!(replica_report_day(&history, None).as_deref(), Some("2026-12-02"));
        history.report_day = Some("2026-12-03".into());
        let mut snapshot = Update {
            group_id: "group".into(), host_epoch: 1, revision: 5, config_revision: 1,
            server_time_ms: chrono::DateTime::parse_from_rfc3339("2026-12-04T00:00:01Z").unwrap().timestamp_millis(),
            snapshot: core.snapshot(), cadence: None, prebreak: false, cycle_id: 1, peer_sound: false,
            incomplete: false, occurrences: Vec::new(), sequence: 0,
        };
        assert_eq!(replica_report_day(&history, Some(&snapshot)).as_deref(), Some("2026-12-04"));
        snapshot.revision = 3;
        assert_eq!(replica_report_day(&history, Some(&snapshot)).as_deref(), Some("2026-12-03"));
        assert_eq!(replica_report_day(&history, None).as_deref(), Some("2026-12-03"));
    }

    #[test]
    fn shared_work_and_rest_seconds_use_the_day_of_the_interval_start() {
        let midnight = chrono::DateTime::parse_from_rfc3339("2026-12-04T00:00:00Z").unwrap().timestamp();
        let mut core = Core::new(Settings::default(), Stats::default());
        core.group_zone = Some("UTC".into());
        for end in [midnight, midnight + 1] {
            core.tick_group_at(Some(0), None, end, 1, end, Some(end));
        }
        core.take_break_now(Some(1));
        core.e.group_break_presented = true;
        core.tick_group_at(Some(0), None, midnight + 3, 2, midnight + 1, Some(midnight + 3));
        for day in ["2026-12-03", "2026-12-04"] {
            let aggregate = &core.stats.days[day];
            assert_eq!((aggregate.screen_secs, aggregate.rest_secs), (1, 1));
        }
    }

    #[test]
    fn indefinite_pause_and_focus_survive_authority_serialization() {
        let settings = Settings::default();
        let mut core = Core::new(settings.clone(), Stats::default());
        core.pause(None);
        core.start_focus_for(Some(25));
        let mut group = new_authority("test".into(), &settings);
        group.engine = core.e;
        let restored: Authority =
            serde_json::from_slice(&serde_json::to_vec(&group).unwrap()).unwrap();
        assert_eq!(restored.engine.pause, Some(None));
        assert_eq!(restored.engine.focus.unwrap().work_mins, Some(25));
    }

    #[test]
    fn a_break_elapsed_while_the_host_was_down_is_not_reported_as_completed() {
        let mut core = Core::new(Settings::default(), Stats::default());
        core.group_zone = Some("UTC".into());
        core.take_break_now(None);
        core.recover_group_break(3_600);
        assert!(core.e.brk.is_none());
        assert!(core.stats.days.is_empty());
    }

    #[test]
    fn a_break_seen_only_as_a_notification_is_not_counted_as_completed() {
        let mut core = Core::new(Settings::default(), Stats::default());
        core.group_zone = Some("UTC".into());
        core.take_break_now(None);
        core.tick_group(Some(0), Some("you're in a call".into()), 1, 3_600);
        assert!(core.e.brk.is_none());
        assert_eq!(
            core.stats
                .days
                .values()
                .map(|d| d.breaks_taken)
                .sum::<u32>(),
            0
        );
    }

    #[test]
    fn work_duration_edits_apply_on_the_next_group_cycle() {
        let mut core = Core::new(Settings::default(), Stats::default());
        core.group_zone = Some("UTC".into());
        core.settings.work_mins = 20;
        core.tick_group(Some(0), None, 1, 1);
        core.settings.work_mins = 10;
        assert_eq!(core.interval_secs(), 1200);
        core.skip_next();
        core.tick_group(Some(0), None, 2, 1);
        assert_eq!(core.interval_secs(), 600);
    }
}
