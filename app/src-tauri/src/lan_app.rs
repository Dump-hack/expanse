//! Glue between the authoritative group, the authenticated transport and local Tauri effects.

use super::{apply, engine, i18n, lan, platform, state, Core, Effect, Settings, Snapshot, Stats};
use crate::lan_state::{
    self, ActionRequest, ActionResult, Authority, DeviceStatus, History, Occurrence, Presence,
    PresenceClock, Protection, SharedConfig, Update, STALE,
};
use crate::setting_assets::{self, Assembly, AssetKey, AssetRef, WireChunk};
use crate::setting_entries::{self, SettingEntries};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{mpsc, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};
use uuid::Uuid;

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct SyncView {
    pub connection: String,
    pub incomplete: bool,
    pub devices: u8,
}

#[derive(Serialize)]
pub struct StatsReport {
    #[serde(flatten)]
    stats: Stats,
    #[serde(skip_serializing_if = "Option::is_none")]
    report_day: Option<String>,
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

// A cached snapshot can seed the offline scheduler, but cannot authorize actions
// or a return to the group. Only a new snapshot from the live session can do that.
#[derive(Serialize, Deserialize)]
struct ClientCheckpoint {
    group_id: String,
    latest: Option<Update>,
    snapshot_received_local_ms: i64,
    offline: Option<OfflineProgress>,
}

#[derive(Serialize, Deserialize)]
struct OfflineProgress {
    #[serde(default)]
    mode: OfflineMode,
    snapshot: Snapshot,
    cadence: engine::OfflineCadence,
    saved_ms: i64,
    inherited_break: bool,
    settings: SettingEntries,
    assets: Vec<VersionedAsset>,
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

struct Runtime {
    role: String,
    group_id: String,
    group: Option<Authority>,
    replica: Option<Update>,
    shared_config: Option<ConfigSnapshot>,
    history: History,
    previous: Option<Core>,
    adopt_on_leave: bool,
    temporary: Option<OfflineMode>,
    offline_assets: Vec<VersionedAsset>,
    participating: bool,
    activity: DeviceStatus,
    peer: Option<(Instant, DeviceStatus)>,
    clock: PresenceClock,
    clock_anchor: (Instant, i64),
    last_tick: Option<i64>,
    received: Option<SnapshotReceipt>,
    last_snapshot: Instant,
    one_way_delay: Duration,
    last_heartbeat: Option<Instant>,
    last_sent_activity: Option<DeviceStatus>,
    last_checkpoint: Instant,
    #[cfg(debug_assertions)]
    diagnostics: ClientStateLog,
    incomplete: bool,
    peer_sound: bool,
    shown: Option<(u64, Instant)>,
    dismissed_break: Option<u64>,
    prebreak: bool,
    seen_occurrences: HashSet<u64>,
    last_pending: Option<String>,
    sent_event: u64,
    received_event: u64,
    pending: HashMap<String, mpsc::SyncSender<ActionResult>>,
    request_seq: u64,
    request_prefix: i64,
    error: Option<String>,
    upload: Option<IncomingAsset>,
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
            history: History::default(),
            previous: None,
            adopt_on_leave: false,
            temporary: None,
            offline_assets: Vec::new(),
            participating: true,
            activity: DeviceStatus::default(),
            peer: None,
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
            peer_sound: false,
            shown: None,
            dismissed_break: None,
            prebreak: false,
            seen_occurrences: HashSet::new(),
            last_pending: None,
            sent_event: 0,
            received_event: 0,
            pending: HashMap::new(),
            request_seq: 0,
            request_prefix: chrono::Utc::now().timestamp_micros(),
            error: None,
            upload: None,
            download: None,
            missing_assets: Vec::new(),
        }
    }

    fn active_client(&self) -> bool {
        self.role == "client" && self.temporary.is_none()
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
        self.active_client() && self.replica.is_some() && self.snapshot_age(now) > STALE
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
        self.role == "client"
            && self.temporary == Some(mode)
            && self.received.is_some_and(|receipt| {
                Some(receipt.session) == session && now.saturating_duration_since(receipt.at) < STALE
            })
            && (mode == OfflineMode::Manual || self.replica.as_ref().zip(self.shared_config.as_ref())
                .is_some_and(|(snapshot, config)| config.host_epoch == snapshot.host_epoch
                    && config.revision >= snapshot.config_revision))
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
        }
        next
    }

    fn connection(&self, status: &lan::LanStatus) -> &'static str {
        if self.temporary.is_some() {
            "temporary_standalone"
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
        self.group
            .as_ref()
            .and_then(|g| g.setting_assets.as_deref())
            .or_else(|| self.shared_config.as_ref().map(|c| c.assets.as_slice()))
            .unwrap_or_default()
    }

    fn request_id(&mut self) -> String {
        self.request_seq += 1;
        format!("{}-{}", self.request_prefix, self.request_seq)
    }

    fn clock_now(&self) -> i64 {
        self.clock_anchor.1 + self.clock_anchor.0.elapsed().as_secs() as i64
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
        if self.temporary.is_some() || !self.participating || (self.active_client() && !self.live()) {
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

    fn live_peer(&self, expected: bool) -> Option<DeviceStatus> {
        expected.then(|| {
            self.peer
                .filter(|(seen, _)| seen.elapsed() < STALE)
                .map_or_else(DeviceStatus::default, |(_, status)| status)
        })
    }
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Control {
    Host {
        device_name: String,
        ip: String,
        port: u16,
    },
    Join {
        device_name: String,
        ip: String,
        port: u16,
        code: String,
        fingerprint: String,
    },
    PairCode,
    Approve {
        device_id: String,
    },
    Reject {
        device_id: String,
    },
    Revoke,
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

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct VersionedAsset {
    asset: AssetRef,
    revision: u64,
    modified_at_ms: i64,
}

#[derive(Serialize, Deserialize)]
struct AssetEdit {
    key: AssetKey,
    content: Option<AssetRef>,
}

#[derive(Serialize, Deserialize)]
struct ConfigUpdate {
    group_id: String,
    host_epoch: u64,
    request_id: String,
    changes: BTreeMap<String, Value>,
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
    pub fn new(dir: PathBuf) -> Self {
        Self {
            network: lan::Lan::new(dir.clone()),
            dir,
            runtime: Mutex::new(Runtime::new()),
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

    fn save_client(&self, runtime: &Runtime, core: &Core, offline: Option<OfflineMode>) -> Result<(), String> {
        let saved_ms = chrono::Utc::now().timestamp_millis();
        let age = runtime.snapshot_age(Instant::now()).saturating_add(runtime.one_way_delay);
        let checkpoint = ClientCheckpoint {
            group_id: runtime.group_id.clone(),
            latest: runtime.replica.clone(),
            snapshot_received_local_ms: saved_ms.saturating_sub(i64::try_from(age.as_millis()).unwrap_or(i64::MAX)),
            offline: offline.map(|mode| OfflineProgress {
                mode,
                snapshot: core.snapshot(),
                cadence: core.offline_cadence(),
                saved_ms,
                inherited_break: core.offline_break_is_inherited(),
                settings: SettingEntries::from_settings(&core.settings, 0, saved_ms),
                assets: if runtime.temporary.is_some() { runtime.offline_assets.clone() } else { runtime.config_assets().to_vec() },
            }),
        };
        lan_state::write(&self.group_path(&runtime.group_id, "client-progress-v1.json"), &checkpoint)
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
        if runtime.temporary.is_some() {
            if let Some(entry) = runtime.offline_assets.iter().find(|entry| &entry.asset.key == key) {
                return key.path(&entry.asset.cache_dir(&self.asset_root(&runtime.group_id)).ok()?).ok();
            }
            return key.path(&self.dir).ok();
        }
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
        // A locked Keychain or a changed ad-hoc signature must never block the
        // main thread from opening Settings or presenting a local break.
        let network = self.network.clone();
        let app = app.clone();
        std::thread::spawn(move || {
            let _result = network.resume();
            #[cfg(debug_assertions)]
            if let Err(error) = &_result {
                let reason = if error.to_ascii_lowercase().contains("keychain") { "keychain_unavailable" } else { "transport_unavailable" };
                super::log_warn!("lan state: startup_resume_failed reason={reason}");
            }
            let _ = app.emit("sync-status", ());
        });
    }

    // Profiles are separate Core instances. No group writes touch the saved single-Mac state.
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
                authority.config.apply_to(&mut active.settings);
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
                active.group_zone = Some(authority.time_zone.clone());
                active.group_now = Some(runtime.clock_now());
                active.e = authority.engine.clone();
                let downtime = engine::now_epoch()
                    .saturating_sub(authority.saved_at)
                    .max(0) as u64;
                if let Some(remaining) = authority.pause_remaining {
                    active.e.pause = (remaining > downtime)
                        .then(|| Some(runtime.clock_now() + (remaining - downtime) as i64));
                }
                active.recover_group_break(downtime);
                if active.e.brk.is_none() {
                    if let Some(id) = authority.break_id.take() {
                        authority.event("break_interrupted", id);
                    }
                }
                authority.host_epoch = authority
                    .host_epoch
                    .checked_add(1)
                    .ok_or("Host epoch exhausted")?;
                authority.engine = active.e.clone();
                authority.saved_at = engine::now_epoch();
                lan_state::write(&path, &authority)
                    .map_err(|e| format!("Cannot save group: {e}"))?;
                core.stats.save(&st.paths.stats);
                core.saved_state().save(&st.paths.state);
                runtime.previous = Some(std::mem::replace(&mut *core, active));
                runtime.group = Some(authority);
            }
            "client" => {
                let mut active = Core::new(core.settings.clone(), Stats::default());
                runtime.last_snapshot = Instant::now();
                if let Ok(cache) = lan_state::read::<ConfigSnapshot>(
                    &self.group_path(&status.group_id, "settings-v2.json"),
                ) {
                    if cache.group_id == status.group_id
                        && cache.entries.apply_to(&mut active.settings).is_ok()
                    {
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
                            let _settings_result = progress.settings.apply_to(&mut active.settings);
                            #[cfg(debug_assertions)]
                            if _settings_result.is_err() {
                                runtime.warn_state("checkpoint_settings_rejected", "invalid_offline_settings");
                            }
                            runtime.offline_assets = progress.assets;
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
                    let mut settings = Settings::load(&st.paths.settings);
                    if runtime.adopt_on_leave {
                        let shared =
                            runtime
                                .group
                                .as_ref()
                                .map(|g| &g.setting_entries)
                                .or_else(|| {
                                    runtime.shared_config.as_ref().map(|config| &config.entries)
                                });
                        if let Some(shared) = shared {
                            if let Err(_error) = shared.apply_to(&mut settings) {
                                super::log_warn!("couldn't adopt LAN settings: {_error}");
                            } else {
                                self.adopt_assets(&runtime, &mut settings);
                                settings.save(&st.paths.settings);
                            }
                        }
                    }
                    let mut previous = runtime.previous.take().unwrap();
                    previous.settings = settings;
                    *core = previous;
                }
                *runtime = Runtime::new();
            }
        }
        runtime.role = role.into();
        runtime.group_id = status.group_id;
        drop(core);
        drop(runtime);
        super::end_break_windows(app, 0);
        super::close_window(app, "prebreak");
        super::close_window(app, "cursor");
        super::refresh_local_settings(app);
        Ok(())
    }

    pub fn get_snapshot(&self, app: &AppHandle) -> Snapshot {
        // The role lock precedes the Core lock throughout this module.
        let runtime = self.runtime.lock().unwrap();
        let st = state(app);
        let core = st.core.lock().unwrap();
        let mut snapshot = if runtime.active_client() {
            runtime
                .replica
                .as_ref()
                .map_or_else(|| core.snapshot(), |u| u.snapshot.clone())
        } else {
            core.snapshot()
        };
        if runtime.temporary.is_some() && core.offline_break_is_inherited() {
            snapshot.break_id = runtime.shown.map(|(id, _)| id);
        }
        decorate(
            &runtime,
            &mut snapshot,
            &self.network.status(),
            &core.settings.language,
        );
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

    pub fn get_stats(&self, app: &AppHandle, scope: Option<&str>) -> StatsReport {
        let runtime = self.runtime.lock().unwrap();
        let st = state(app);
        let core = st.core.lock().unwrap();
        let stats = match scope {
            Some("local") => runtime
                .previous
                .as_ref()
                .map_or_else(|| core.stats.clone(), |p| p.stats.clone()),
            Some("offline") if runtime.temporary.is_some() => core.stats.clone(),
            Some("offline") if runtime.role == "client" => {
                Stats::load(&self.temporary_path(&runtime.group_id))
            }
            Some("shared") if runtime.temporary.is_some() || runtime.active_client() => {
                runtime.history.stats.clone()
            }
            Some("shared") if runtime.group.is_none() => Stats::default(),
            _ if runtime.active_client() => runtime.history.stats.clone(),
            _ => core.stats.clone(),
        };
        let shared = scope == Some("shared") || (scope.is_none() && (runtime.active_client() || runtime.group.is_some()));
        let report_day = if shared {
            runtime.group.as_ref().map(|g| group_day(&g.time_zone, engine::now_epoch()))
                .or_else(|| replica_report_day(&runtime.history, runtime.replica.as_ref()))
        } else {
            None
        };
        StatsReport { stats, report_day }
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
        } else if runtime.role == "client" {
            let st = state(app);
            let core = st.core.lock().unwrap();
            if runtime.temporary.is_some() {
                core.stats.save(&self.temporary_path(&runtime.group_id));
            }
            let _saved = self.save_client(&runtime, &core, runtime.temporary);
            #[cfg(debug_assertions)]
            if _saved.is_err() {
                let mut runtime = runtime;
                runtime.warn_state("checkpoint_save_failed", "client_progress_write");
            }
        }
    }

    pub fn sound_allowed(&self) -> bool {
        let runtime = self.runtime.lock().unwrap();
        if runtime.active_client() {
            runtime.replica.as_ref().is_some_and(|u| u.peer_sound)
        } else {
            runtime.group.is_none() || !runtime.peer_sound
        }
    }

    pub fn status(&self) -> Value {
        let status = self.network.status();
        let runtime = self.runtime.lock().unwrap();
        let manual = runtime.temporary == Some(OfflineMode::Manual);
        let connection = runtime.connection(&status);
        let pending_name = status.pending.as_ref().map(|p| &p.name);
        let peer_name = status.peer.as_ref().map(|p| &p.name);
        json!({
            "role": status.role, "connection": connection, "device_name": status.device_name,
            "interfaces": lan::interfaces().unwrap_or_default(), "host_ip": status.ip, "port": status.port,
            "group_id": status.group_id, "fingerprint": status.fingerprint, "pairing_code": status.pair_code,
            "expires_at": status.expires_at, "pending_peer": status.pending, "pending_peer_name": pending_name,
            "peer_name": peer_name, "last_sync": if runtime.active_client() {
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
        if !cfg!(target_os = "macos") {
            return Err("LAN sync is available on macOS".into());
        }
        match request {
            Control::Host {
                device_name,
                ip,
                port,
            } => self.network.host(device_name, ip, port)?,
            Control::Join {
                device_name,
                ip,
                port,
                fingerprint,
                code,
            } => self
                .network
                .pair(device_name, ip, port, fingerprint, code)?,
            Control::PairCode => self.network.new_code()?,
            Control::Approve { device_id } => self.network.approve(device_id, true)?,
            Control::Reject { device_id } => self.network.approve(device_id, false)?,
            Control::Revoke => self.network.revoke()?,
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
            let _ = self.network.leave();
            return Err(error);
        }
        super::broadcast(app);
        Ok(self.status())
    }

    fn change_temporary(&self, app: &AppHandle, change: OfflineChange) -> Result<(), String> {
        let _presentation = self.presentation.lock().unwrap();
        let mut runtime = self.runtime.lock().unwrap();
        let now = Instant::now();
        let (target, allowed) = match change {
            OfflineChange::Enter(OfflineMode::Disconnected) => {
                // A snapshot may have arrived between the ticker's check and the transition.
                if !runtime.should_fall_back(now) {
                    return Ok(());
                }
                (Some(OfflineMode::Disconnected), true)
            }
            OfflineChange::Enter(OfflineMode::Manual) => (
                Some(OfflineMode::Manual),
                runtime.active_client() && !(self.network.status().online && runtime.live()),
            ),
            OfflineChange::Return(mode) => (None, runtime.can_return(mode, self.network.session_id(), now)),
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
        let mut next = if enable {
            runtime.offline_core(core.settings.clone(), Stats::load(&self.temporary_path(&runtime.group_id)), now)
        } else {
            let mut settings = runtime.previous.as_ref().map_or_else(|| core.settings.clone(), |p| p.settings.clone());
            if let Some(config) = &runtime.shared_config {
                let applied = config.entries.apply_to(&mut settings);
                #[cfg(debug_assertions)]
                if applied.is_err() { runtime.warn_state(failed_event, "invalid_shared_settings"); }
                applied?;
            }
            let saved = lan_state::write(&self.temporary_path(&runtime.group_id), &core.stats);
            #[cfg(debug_assertions)]
            if saved.is_err() { runtime.warn_state(failed_event, "offline_history_write"); }
            saved.map_err(|error| format!("Cannot save offline history: {error}"))?;
            Core::new(settings, Stats::default())
        };
        let keep_overlay = runtime.shown.is_some_and(|(id, deadline)| deadline > now
            && runtime.replica.as_ref().is_some_and(|u| u.snapshot.break_id == Some(id))
            && if enable { next.offline_break_is_inherited() } else { core.offline_break_is_inherited() });
        let checkpoint = self.save_client(&runtime, &next, target);
        #[cfg(debug_assertions)]
        if checkpoint.is_err() { runtime.warn_state(failed_event, "checkpoint_write"); }
        checkpoint?;
        if !enable {
            if !keep_overlay {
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
        runtime.offline_assets = if enable { runtime.config_assets().to_vec() } else { Vec::new() };
        runtime.temporary = target;
        runtime.error = None;
        #[cfg(debug_assertions)]
        {
            let (event, reason) = match change {
                OfflineChange::Enter(OfflineMode::Disconnected) => ("offline_fallback", "snapshot_timeout"),
                OfflineChange::Enter(OfflineMode::Manual) => ("offline_fallback", "user_request"),
                OfflineChange::Return(OfflineMode::Disconnected) => ("return_automatic", "accepted_authority"),
                OfflineChange::Return(OfflineMode::Manual) => ("return_confirmed", "user_request"),
            };
            super::log_info!("{}", state_log_line(event, reason, runtime.snapshot_age(now), runtime.replica.as_ref()));
            if enable {
                runtime.diagnostics.gap_open = true;
                if let Some((id, deadline)) = runtime.shown.filter(|(id, _)| keep_overlay && runtime.dismissed_break != Some(*id)) {
                    runtime.diagnostics.inherited_overlay = Some((id, deadline));
                    super::log_info!("lan state: inherited_overlay_retained break_id={id} remaining_ms={}",
                        deadline.saturating_duration_since(now).as_millis());
                }
            } else if !keep_overlay {
                runtime.finish_overlay_log("return_to_host");
            }
        }
        if !keep_overlay {
            runtime.shown = None;
        }
        runtime.prebreak = false;
        drop(core);
        drop(runtime);
        if !keep_overlay {
            if had_break {
                super::media::resume_paused();
            }
            super::end_break_windows(app, 0);
        }
        super::close_window(app, "prebreak");
        super::close_window(app, "cursor");
        let _ = app.emit("sync-reminders", Vec::<u64>::new());
        super::refresh_local_settings(app);
        drop(_presentation);
        if !enable {
            self.present(app, Vec::new());
        }
        let _ = app.emit("sync-status", ());
        Ok(())
    }

    pub fn emergency_exit(&self, app: &AppHandle, break_id: Option<u64>) -> Result<(), String> {
        self.break_window_action(app, break_id, lan::BreakScreenAction::CloseOverlay)
    }

    pub fn lock_break_screens(&self, app: &AppHandle, break_id: Option<u64>) -> Result<(), String> {
        self.break_window_action(app, break_id, lan::BreakScreenAction::LockScreen)
    }

    fn break_window_action(
        &self,
        app: &AppHandle,
        break_id: Option<u64>,
        action: lan::BreakScreenAction,
    ) -> Result<(), String> {
        let _presentation = self.presentation.lock().unwrap();
        let session = self.network.session_id();
        let mut runtime = self.runtime.lock().unwrap();
        let mut to_peer = None;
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
            if break_id == actual
                && runtime.participating
                && (!runtime.active_client() || runtime.live())
            {
                to_peer = session.zip(current);
            }
        }
        drop(runtime);
        // Queue the authenticated peer's request before locking this OS session.
        // No network round trip is needed for either local escape or local lock.
        let delivery = if let Some((session, command)) = to_peer {
            self.network.send_break_screen(session, command)
        } else {
            Ok(())
        };
        Self::apply_screen_control(app, action);
        delivery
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
        if received.elapsed() >= STALE || self.network.session_id() != Some(session) {
            return;
        }
        let mut runtime = self.runtime.lock().unwrap();
        if !runtime.accepts_screen_control(&command) {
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
        if runtime.temporary.is_some() || runtime.role == "standalone" || (runtime.active_client() && !runtime.live()) {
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

    pub fn persist_private_settings(&self, app: &AppHandle) {
        let mut runtime = self.runtime.lock().unwrap();
        let st = state(app);
        let mut settings = st.core.lock().unwrap().settings.clone();
        if let Some(previous) = &mut runtime.previous {
            SharedConfig::from_settings(&previous.settings).apply_to(&mut settings);
            previous.settings = settings.clone();
        }
        settings.save(&st.paths.settings);
    }

    pub fn timer_action(
        &self,
        app: &AppHandle,
        name: &str,
        arg: Option<i64>,
        break_id: Option<u64>,
        occurrence_id: Option<u64>,
        wait: bool,
    ) -> Option<Result<(), String>> {
        if !super::is_timer_action(name) {
            return None;
        }
        let presentation = self.presentation.lock().unwrap();
        let mut runtime = self.runtime.lock().unwrap();
        if runtime.role == "standalone" {
            if break_id.is_some() || occurrence_id.is_some() {
                return Some(Err("State updated".into()));
            }
            return None;
        }
        if runtime.temporary.is_some() {
            let st = state(app);
            let mut core = st.core.lock().unwrap();
            if !runtime.accepts_offline_action(&core, break_id, occurrence_id) {
                return Some(Err("State updated".into()));
            }
            let inherited = core.offline_break_is_inherited();
            let effects = super::timer_action_on(&mut core, name, arg);
            if inherited && !core.offline_break_is_inherited() {
                #[cfg(debug_assertions)]
                runtime.finish_overlay_log("local_end");
                runtime.dismissed_break = runtime.shown.take().map(|(id, _)| id);
            }
            drop(core);
            drop(runtime);
            apply(app, effects);
            return Some(Ok(()));
        }
        drop(presentation);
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
        };
        if runtime.group.is_some() {
            drop(runtime);
            return Some(self.handle_action(app, request).error.map_or(Ok(()), Err));
        }
        let result = self.send_request(
            runtime,
            "ACTION_REQUEST",
            &request.request_id,
            &request,
            wait,
        );
        Some(result)
    }

    fn send_request(
        &self,
        mut runtime: std::sync::MutexGuard<'_, Runtime>,
        kind: &str,
        id: &str,
        request: &impl Serialize,
        wait: bool,
    ) -> Result<(), String> {
        let receiver = if wait {
            let (sender, receiver) = mpsc::sync_channel(1);
            runtime.pending.insert(id.into(), sender);
            Some(receiver)
        } else {
            None
        };
        drop(runtime);
        let sent = serde_json::to_value(request)
            .map_err(|e| e.to_string())
            .and_then(|p| self.network.send(kind, p));
        let result = sent.and_then(|_| match receiver {
            None => Ok(()),
            Some(r) => r
                .recv_timeout(Duration::from_secs(3))
                .map_err(|_| "Host confirmation timed out".to_string())?
                .error
                .map_or(Ok(()), Err),
        });
        self.runtime.lock().unwrap().pending.remove(id);
        result
    }

    fn handle_action(&self, app: &AppHandle, request: ActionRequest) -> ActionResult {
        let mut runtime = self.runtime.lock().unwrap();
        let result = |error| ActionResult {
            request_id: request.request_id.clone(),
            error,
        };
        let Some(mut group) = runtime.group.take() else {
            return result(Some("The host is unavailable".into()));
        };
        if let Some(previous) = group
            .actions
            .iter()
            .find(|r| r.request_id == request.request_id)
            .cloned()
        {
            runtime.group = Some(group);
            return previous;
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
        let reply = result(None);
        group.actions.push_back(reply.clone());
        if group.actions.len() > 512 {
            group.actions.pop_front();
        }
        let saved = self.advance(&mut runtime, &mut group, &mut core, &mut effects, true);
        if saved.is_err() {
            core.e = before.engine.clone();
            core.stats = before.stats.clone();
            group = before;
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
    ) -> Option<Result<Option<u64>, String>> {
        let mut runtime = self.runtime.lock().unwrap();
        if runtime.role == "standalone" {
            return None;
        }
        if runtime.temporary.is_some() {
            let st = state(app);
            let mut core = st.core.lock().unwrap();
            let previous = std::mem::replace(&mut core.settings, settings);
            if let Err(error) = self.save_client(&runtime, &core, runtime.temporary) {
                core.settings = previous;
                return Some(Err(error));
            }
            drop(core);
            drop(runtime);
            super::refresh_local_settings(app);
            return Some(Ok(None));
        }
        let Some(revision) = runtime.config_revision() else {
            return Some(Err("Shared settings are unavailable".into()));
        };
        let base = match base {
            Some(base) => base,
            None if expected == Some(revision) => state(app).core.lock().unwrap().settings.clone(),
            None => return Some(Err("Shared settings changed. Reload and try again.".into())),
        };
        let changes = setting_entries::changes(&base, &settings);
        if !changes.is_empty() {
            if let Err(error) = self.submit_config(app, runtime, changes, None) {
                return Some(Err(error));
            }
            runtime = self.runtime.lock().unwrap();
        }
        let st = state(app);
        let mut core = st.core.lock().unwrap();
        apply_local_setting_changes(&mut core.settings, &base, &settings);
        if let Some(previous) = runtime.previous.as_mut() {
            if apply_local_setting_changes(&mut previous.settings, &base, &settings) {
                previous.settings.save(&st.paths.settings);
            }
        }
        let revision = runtime.config_revision();
        drop(core);
        drop(runtime);
        super::refresh_local_settings(app);
        Some(Ok(revision))
    }

    fn submit_config(
        &self,
        app: &AppHandle,
        mut runtime: std::sync::MutexGuard<'_, Runtime>,
        changes: BTreeMap<String, Value>,
        asset: Option<AssetEdit>,
    ) -> Result<(), String> {
        let update = ConfigUpdate {
            group_id: runtime.group_id.clone(),
            host_epoch: runtime
                .config_epoch()
                .ok_or("Shared settings are unavailable")?,
            request_id: runtime.request_id(),
            changes,
            asset,
        };
        if runtime.group.is_some() {
            drop(runtime);
            self.handle_config(app, update).error.map_or(Ok(()), Err)
        } else if runtime.live() {
            self.send_request(runtime, "CONFIG_UPDATE", &update.request_id, &update, true)
        } else {
            Err("The host is unavailable".into())
        }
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
        if runtime.temporary.is_some() {
            return Some((|| {
                let asset = if let Some(data) = data {
                    let asset = AssetRef::from_content(key.clone(), data.as_bytes())?;
                    asset.write_content(&asset.cache_dir(&self.asset_root(&runtime.group_id))?, data.as_bytes())?;
                    Some(asset)
                } else {
                    None
                };
                let previous_assets = runtime.offline_assets.clone();
                runtime.offline_assets.retain(|entry| entry.asset.key != key);
                if let Some(asset) = asset {
                    runtime.offline_assets.push(VersionedAsset { asset, revision: 0, modified_at_ms: chrono::Utc::now().timestamp_millis() });
                }
                let st = state(app);
                let mut core = st.core.lock().unwrap();
                let previous_settings = core.settings.clone();
                edit(&mut core.settings);
                if let Err(error) = self.save_client(&runtime, &core, runtime.temporary) {
                    core.settings = previous_settings;
                    runtime.offline_assets = previous_assets;
                    return Err(error);
                }
                drop(core);
                drop(runtime);
                let _ = app.emit("sync-assets", ());
                super::refresh_local_settings(app);
                Ok(())
            })());
        }
        let group_id = runtime.group_id.clone();
        let host = runtime.group.is_some();
        if !host && !runtime.live() {
            return Some(Err("The host is unavailable".into()));
        }
        drop(runtime);
        Some((|| {
            let content = if let Some(data) = data {
                let bytes = data.as_bytes();
                let asset = AssetRef::from_content(key.clone(), bytes)?;
                if !host {
                    for index in 0..asset.chunk_count() {
                        let mut runtime = self.runtime.lock().unwrap();
                        if runtime.group_id != group_id
                            || !runtime.active_client()
                            || !runtime.live()
                        {
                            return Err("The host is unavailable".into());
                        }
                        let upload = AssetUpload {
                            group_id: group_id.clone(),
                            host_epoch: runtime.config_epoch().ok_or("The host is unavailable")?,
                            request_id: runtime.request_id(),
                            chunk: asset.chunk(bytes, index)?,
                        };
                        self.send_request(
                            runtime,
                            "ASSET_UPLOAD",
                            &upload.request_id,
                            &upload,
                            true,
                        )?;
                    }
                }
                asset.write_content(&asset.cache_dir(&self.asset_root(&group_id))?, bytes)?;
                Some(asset)
            } else {
                None
            };
            let runtime = self.runtime.lock().unwrap();
            if runtime.group_id != group_id || runtime.temporary.is_some() {
                return Err("Shared settings changed. Reload and try again.".into());
            }
            let base = state(app).core.lock().unwrap().settings.clone();
            let mut desired = base.clone();
            edit(&mut desired);
            let changes = setting_entries::changes(&base, &desired);
            self.submit_config(app, runtime, changes, Some(AssetEdit { key, content }))
        })())
    }

    fn handle_config(&self, app: &AppHandle, update: ConfigUpdate) -> ActionResult {
        let result = |error| ActionResult {
            request_id: update.request_id.clone(),
            error,
        };
        let mut runtime = self.runtime.lock().unwrap();
        let Runtime { group, upload, .. } = &mut *runtime;
        let Some(group) = group else {
            return result(Some("The host is unavailable".into()));
        };
        if let Some(previous) = group
            .actions
            .iter()
            .find(|r| r.request_id == update.request_id)
        {
            return previous.clone();
        }
        if update.request_id.is_empty() || update.request_id.len() > 128 {
            return result(Some("Invalid settings request".into()));
        }
        if update.group_id != group.group_id || update.host_epoch != group.host_epoch {
            return result(Some(
                "Shared settings changed. Reload and try again.".into(),
            ));
        }
        if serde_json::to_vec(&update.changes).map_or(true, |bytes| bytes.len() > 96 * 1024) {
            return result(Some("Invalid shared settings".into()));
        }
        let mut next = group.clone();
        let Some(revision) = next.config_revision.checked_add(1) else {
            return result(Some("Settings revision exhausted".into()));
        };
        let assets = next.setting_assets.get_or_insert_with(Vec::new);
        let previous_time = assets
            .iter()
            .map(|entry| entry.modified_at_ms)
            .chain(std::iter::once(next.setting_entries.updated_at()))
            .max()
            .unwrap_or(0);
        let modified_at_ms = chrono::Utc::now()
            .timestamp_millis()
            .max(previous_time.saturating_add(1));
        let settings_changed;
        match next
            .setting_entries
            .merge(update.changes, revision, modified_at_ms)
        {
            Ok(changed) => settings_changed = changed,
            Err(error) => return result(Some(error)),
        }
        let st = state(app);
        let mut active = st.core.lock().unwrap();
        let mut settings = active.settings.clone();
        if let Err(error) = next.setting_entries.apply_to(&mut settings) {
            return result(Some(error));
        }
        let mut asset_changed = false;
        if let Some(edit) = update.asset {
            let keys = match AssetKey::from_settings(&settings) {
                Ok(keys) => keys,
                Err(error) => return result(Some(error)),
            };
            if keys.contains(&edit.key) != edit.content.is_some() {
                return result(Some("The shared setting does not match its asset".into()));
            }
            let before = assets
                .iter()
                .find(|entry| entry.asset.key == edit.key)
                .map(|entry| &entry.asset);
            asset_changed = before != edit.content.as_ref();
            if asset_changed {
                if let Some(asset) = edit.content {
                    if asset.key != edit.key {
                        return result(Some("Invalid shared setting asset".into()));
                    }
                    let dir = match asset.cache_dir(&self.asset_root(&next.group_id)) {
                        Ok(dir) => dir,
                        Err(error) => return result(Some(error)),
                    };
                    if !asset.matches_file(&dir).unwrap_or(false) {
                        if upload
                            .as_ref()
                            .is_none_or(|transfer| transfer.asset != asset)
                        {
                            return result(Some(
                                "The shared setting asset was not uploaded".into(),
                            ));
                        }
                        if let Err(error) = upload.take().unwrap().assembly.install(&dir) {
                            return result(Some(error));
                        }
                    }
                    assets.retain(|entry| entry.asset.key != edit.key);
                    assets.push(VersionedAsset {
                        asset,
                        revision,
                        modified_at_ms,
                    });
                } else {
                    assets.retain(|entry| entry.asset.key != edit.key);
                }
            }
        }
        if serde_json::to_vec(&next.setting_entries).map_or(true, |bytes| bytes.len() > 96 * 1024) {
            return result(Some("Invalid shared settings".into()));
        }
        let hide_prebreak = next.prebreak_visible && !settings.prebreak_enabled;
        if hide_prebreak {
            next.prebreak_visible = false;
        }
        if settings_changed || asset_changed {
            next.config = SharedConfig::from_settings(&settings);
            next.config_revision = revision;
            next.revision += 1;
            if let Err(error) = lan::validate_config_frame(json!(ConfigSnapshot::from(&next))) {
                return result(Some(error));
            }
        }
        next.actions.push_back(result(None));
        if next.actions.len() > 512 {
            next.actions.pop_front();
        }
        if let Err(error) =
            lan_state::write(&self.group_path(&next.group_id, "authority-v1.json"), &next)
        {
            return result(Some(format!("Cannot save group settings: {error}")));
        }
        active.settings = settings;
        *group = next;
        drop(active);
        drop(runtime);
        if settings_changed || asset_changed {
            self.publish(app, true);
            if hide_prebreak {
                self.present(app, vec![Effect::HidePrebreak]);
            }
            super::refresh_local_settings(app);
            let _ = app.emit("sync-config", ());
        }
        if asset_changed {
            let _ = app.emit("sync-assets", ());
        }
        result(None)
    }

    pub fn tick(&self, app: &AppHandle, idle: u64, protection: Option<Protection>) -> bool {
        let mut runtime = self.runtime.lock().unwrap();
        let now = Instant::now();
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
            && runtime.can_return(OfflineMode::Disconnected, self.network.session_id(), now)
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
        if runtime.role == "standalone" {
            return false;
        }
        let presence = if !runtime.participating || runtime.temporary.is_some() {
            Presence::Excluded
        } else {
            match platform::sync_screen_state() {
                Some((_, true)) => Presence::Sleeping,
                Some((true, _)) => Presence::Locked,
                Some(_) if idle < engine::AWAY_SECS => Presence::Active(idle),
                Some(_) => Presence::Idle,
                None => Presence::Unknown,
            }
        };
        runtime.activity = DeviceStatus {
            presence,
            protection,
        };
        if runtime.role == "client" {
            let activity = runtime.activity;
            let changed = runtime.last_sent_activity.map_or(true, |old| {
                std::mem::discriminant(&old.presence) != std::mem::discriminant(&activity.presence)
                    || old.protection != activity.protection
            });
            if changed
                || runtime
                    .last_heartbeat
                    .map_or(true, |t| t.elapsed() >= Duration::from_secs(2))
            {
                if self.network.send("DEVICE_STATUS", json!(activity)).is_ok() {
                    runtime.last_heartbeat = Some(Instant::now());
                    runtime.last_sent_activity = Some(activity);
                }
            }
            let active = runtime.temporary.is_none();
            drop(runtime);
            if active {
                self.present(app, Vec::new());
            }
            return active;
        }
        let Some(mut group) = runtime.group.take() else {
            return true;
        };
        let now = Instant::now();
        let status = self.network.status();
        let peer = runtime.live_peer(status.peer.is_some());
        let local = runtime.activity;
        let (sample, protect, incomplete, peer_sound) = runtime.clock.sample(now, local, peer);
        runtime.incomplete = incomplete;
        runtime.peer_sound = peer_sound;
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
            core.e.group_break_presented |= can_overlay(local) || peer.is_some_and(can_overlay);
        }
        let sample = if elapsed <= 3 { sample } else { None };
        let end_utc = engine::now_epoch();
        let interval_start = end_utc - 1;
        let interval_day = group_day(&group.time_zone, interval_start);
        let old_screen_secs = core.stats.days.get(&interval_day).map_or(0, |day| day.screen_secs);
        let mut effects = core.tick_group_at(
            sample,
            protect.map(|p| i18n::tr(lang, p.label(), &[])),
            mono,
            elapsed,
            end_utc,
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
        let saved = self.advance(&mut runtime, &mut group, &mut core, &mut effects, false);
        if saved.is_err() {
            core.e = before.engine.clone();
            core.stats = before.stats.clone();
            group = before;
        }
        runtime.group = Some(group);
        drop(core);
        drop(runtime);
        if saved.is_ok() {
            self.publish(app, false);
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
        action: bool,
    ) -> Result<(), String> {
        let next = |g: &mut Authority| {
            g.occurrence_seq += 1;
            g.occurrence_seq
        };
        let prebreak_changed = group.update_prebreak(effects);
        let mut changed = action || prebreak_changed;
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
                            .live_peer(self.network.status().peer.is_some())
                            .is_some_and(can_overlay);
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
                    }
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
        {
            group.cycle_id += 1;
            changed = true;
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
        let mut runtime = self.runtime.lock().unwrap();
        let Some(g) = &runtime.group else { return };
        if !self.network.status().online || runtime.error.is_some() {
            return;
        }
        let st = state(app);
        let core = st.core.lock().unwrap();
        let mut snapshot = core.snapshot();
        snapshot.break_id = g.break_id;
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
            peer_sound: runtime.peer_sound,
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
        if let Some((config, stats)) = extra {
            let _ = self.network.send("CONFIG_UPDATE", config);
            let _ = self.network.send("STATS_SYNC", stats);
        }
        if let Some(frame) = events_frame {
            if self.network.send("STATE_EVENT", frame).is_ok() {
                runtime.sent_event = update.sequence;
            }
        }
        let _ = self.network.send("STATE_SNAPSHOT", json!(update));
    }

    fn queue_assets(&self, runtime: &mut Runtime) {
        let root = self.asset_root(&runtime.group_id);
        runtime.missing_assets = runtime
            .config_assets()
            .iter()
            .filter_map(|entry| {
                let asset = &entry.asset;
                let dir = asset.cache_dir(&root).ok()?;
                let path = asset.key.path(&dir).ok()?;
                (!path
                    .metadata()
                    .is_ok_and(|meta| meta.len() == asset.bytes as u64))
                .then(|| asset.clone())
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
        if !runtime.active_client() || !runtime.live() {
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
        if self.network.send("ASSET_REQUEST", json!(request)).is_ok() {
            transfer.requested_at = Some(Instant::now());
        }
    }

    fn receive_asset(&self, app: &AppHandle, chunk: WireChunk) {
        let mut runtime = self.runtime.lock().unwrap();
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
        drop(runtime);
        match saved {
            Ok(()) => {
                let _ = app.emit("sync-assets", ());
            }
            Err(_error) => super::log_warn!("couldn't store LAN setting asset: {_error}"),
        }
    }

    fn accept_asset_upload(&self, upload: AssetUpload) -> ActionResult {
        let mut runtime = self.runtime.lock().unwrap();
        let result = (|| {
            if runtime.group_id != upload.group_id
                || runtime.config_epoch() != Some(upload.host_epoch)
                || upload.request_id.is_empty()
                || upload.request_id.len() > 128
            {
                return Err("Invalid settings asset upload".into());
            }
            if upload.chunk.index == 0 {
                runtime.upload = Some(IncomingAsset::new(upload.chunk.asset.clone())?);
            }
            let transfer = runtime
                .upload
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
        }
    }

    fn receive(&self, app: &AppHandle, kind: &str, payload: Value, receipt: SnapshotReceipt) {
        let active_role = self.runtime.lock().unwrap().role.clone();
        match (active_role.as_str(), kind) {
            ("host", "DEVICE_STATUS") => {
                if let Ok(status) = serde_json::from_value(payload) {
                    self.runtime.lock().unwrap().peer = Some((Instant::now(), status));
                }
            }
            ("host", "ACTION_REQUEST") => {
                if let Ok(request) = serde_json::from_value(payload) {
                    let result = self.handle_action(app, request);
                    let _ = self.network.send("ACTION_RESULT", json!(result));
                }
            }
            ("host", "CONFIG_UPDATE") => {
                if let Ok(request) = serde_json::from_value(payload) {
                    let result = self.handle_config(app, request);
                    let _ = self.network.send("ACTION_RESULT", json!(result));
                }
            }
            ("host", "ASSET_UPLOAD") => {
                if let Ok(upload) = serde_json::from_value(payload) {
                    let result = self.accept_asset_upload(upload);
                    let _ = self.network.send("ACTION_RESULT", json!(result));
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
                            let _ = self.network.send("ASSET_CHUNK", json!(chunk));
                        }
                    }
                }
            }
            ("client", "ASSET_CHUNK") => {
                if let Ok(chunk) = serde_json::from_value(payload) {
                    self.receive_asset(app, chunk);
                }
            }
            ("host", "RESYNC_REQUEST") => self.publish(app, true),
            ("client", "ACTION_RESULT") => {
                if let Ok(result) = serde_json::from_value::<ActionResult>(payload) {
                    if let Some(sender) = self
                        .runtime
                        .lock()
                        .unwrap()
                        .pending
                        .remove(&result.request_id)
                    {
                        let _ = sender.send(result);
                    }
                }
            }
            ("client", "CONFIG_UPDATE") => {
                if let Ok(update) = serde_json::from_value::<ConfigSnapshot>(payload) {
                    let mut runtime = self.runtime.lock().unwrap();
                    if update.group_id != runtime.group_id
                        || update.entries.is_empty()
                        || update.assets.iter().any(|entry| {
                            entry.revision > update.revision
                                || entry
                                    .asset
                                    .cache_dir(&self.asset_root(&update.group_id))
                                    .is_err()
                        })
                        || runtime.shared_config.as_ref().is_some_and(|cached| {
                            (cached.host_epoch, cached.revision)
                                >= (update.host_epoch, update.revision)
                        })
                    {
                        return;
                    }
                    let st = state(app);
                    let mut core = st.core.lock().unwrap();
                    let mut settings = core.settings.clone();
                    if update.entries.apply_to(&mut settings).is_err() {
                        return;
                    }
                    let path = self.group_path(&update.group_id, "settings-v2.json");
                    if let Err(_error) = lan_state::write(&path, &update) {
                        super::log_warn!("couldn't cache LAN settings: {_error}");
                        return;
                    }
                    let active = runtime.temporary.is_none();
                    if active {
                        core.settings = settings;
                    }
                    runtime.shared_config = Some(update);
                    self.queue_assets(&mut runtime);
                    drop(core);
                    drop(runtime);
                    if active {
                        super::refresh_local_settings(app);
                    }
                    let _ = app.emit("sync-config", ());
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
                    runtime.history = history;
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
        let is_live = !is_client || runtime.live();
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
        let retain_offline_overlay = is_client && !is_live && runtime.activity.can_present();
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
        runtime
            .seen_occurrences
            .retain(|id| active_ids.contains(id));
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
                            !runtime.peer_sound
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
                    lan::LanEvent::Connected => {
                        if sync.network.status().role == "client" {
                            let mut runtime = sync.runtime.lock().unwrap();
                            sync.queue_assets(&mut runtime);
                            let activity = runtime.activity;
                            let _ = sync.network.send("DEVICE_STATUS", json!(activity));
                        }
                        sync.publish(&app, true);
                        let _ = app.emit("sync-status", ());
                    }
                    lan::LanEvent::Disconnected => {
                        let mut runtime = sync.runtime.lock().unwrap();
                        runtime.peer = None;
                        #[cfg(debug_assertions)]
                        runtime.observe_gap("transport_disconnected", Instant::now());
                        runtime.received = None;
                        runtime.pending.clear();
                        runtime.upload = None;
                        runtime.download = None;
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
            sync.request_asset();
            let pending = status.pending.map(|p| p.device_id);
            let mut runtime = sync.runtime.lock().unwrap();
            if let Some(pending) = pending.filter(|id| Some(id) != runtime.last_pending.as_ref()) {
                runtime.last_pending = Some(pending);
                drop(runtime);
                super::open_settings(&app);
                let _ = app.emit("sync-status", ());
            }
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

fn decorate(runtime: &Runtime, snapshot: &mut Snapshot, network: &lan::LanStatus, language: &str) {
    if runtime.role == "standalone" {
        return;
    }
    let connection = runtime.connection(network);
    let connected = connection == "connected";
    snapshot.sync = Some(SyncView {
        connection: connection.into(),
        incomplete: runtime.incomplete,
        devices: if connected { 2 } else { 1 },
    });
    if let Some(g) = &runtime.group {
        snapshot.break_id = g.break_id;
    }
    if let Some(update) = runtime.replica.as_ref().filter(|_| runtime.active_client()) {
        let elapsed = runtime.projection_age(Instant::now()).as_secs();
        project_countdown(snapshot, elapsed, update.server_time_ms, language);
    }
    if runtime.active_client() && !connected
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
                let left = until.saturating_sub(server_ms.div_euclid(1000)).max(0) as u64;
                snapshot.label = label("Paused — resumes in {t}", left.saturating_sub(seconds));
            }
        }
        _ => {}
    }
}

fn can_overlay(device: DeviceStatus) -> bool {
    device.can_present() && !device.protection.is_some_and(Protection::suppress_overlay)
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
    match request.name.as_str() {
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
        runtime.replica = Some(replica_from(&core));
        runtime.received = None; // explicit transport disconnect retains the last authority sample
        assert!(!runtime.should_fall_back(received + STALE));
        let boundary = received + STALE + Duration::from_millis(1);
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
        assert!(!runtime.can_return(OfflineMode::Disconnected, other, now));
        assert!(!runtime.can_return(OfflineMode::Disconnected, active, now + STALE));
        assert!(runtime.can_return(OfflineMode::Disconnected, active, now));
        assert!(!runtime.can_return(OfflineMode::Manual, active, now));

        runtime.temporary = Some(OfflineMode::Manual);
        assert!(!runtime.can_return(OfflineMode::Disconnected, active, now));
        assert!(runtime.can_return(OfflineMode::Manual, active, now));
    }

    #[test]
    fn offline_checkpoint_preserves_identity_progress_and_recovery_mode() {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let app = LanApp::new(dir.clone());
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
        };
        assert_eq!(
            validate_action(&group, &core, &request),
            Err("State updated")
        );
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
            core.tick_group_at(Some(0), None, end, 1, end);
        }
        core.take_break_now(Some(1));
        core.e.group_break_presented = true;
        core.tick_group_at(Some(0), None, midnight + 3, 2, midnight + 1);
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
