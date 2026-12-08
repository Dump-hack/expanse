//! Data the authority may receive from or publish to a trusted LAN peer.

use crate::engine::{self, Engine, Snapshot};
use crate::settings::{Focus, OfficeHours, PlannedBreak, Reminder, Settings, SmartPause};
use crate::stats::Stats;
use serde::{Deserialize, Serialize};
use std::collections::{HashSet, VecDeque};
use std::io::{self, Write};
use std::path::Path;
use std::time::{Duration, Instant};

pub const STALE: Duration = Duration::from_secs(6);
pub const MAX_ACTIVE_CUSTOM_REMINDERS: usize = 5;
pub const MAX_ACTIVE_PLANNED_BREAKS: usize = 64;

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Protection {
    Fullscreen,
    Focus,
    App,
    Sharing,
    Call,
}

impl Protection {
    pub fn label(self) -> &'static str {
        match self {
            Self::Fullscreen => "a fullscreen app is running",
            Self::Focus => "Do Not Disturb is on",
            Self::App => "a protected app is open",
            Self::Sharing => "you're sharing or recording your screen",
            Self::Call => "you're in a call",
        }
    }

    fn priority(self) -> u8 {
        match self {
            Self::Fullscreen => 0,
            Self::App | Self::Focus => 1,
            Self::Call | Self::Sharing => 2,
        }
    }

    pub fn suppress_overlay(self) -> bool {
        matches!(self, Self::Sharing | Self::Call)
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Presence {
    Active(u64),
    Idle,
    Locked,
    Sleeping,
    Excluded,
    Unknown,
}

#[derive(Serialize, Deserialize, Clone, Copy)]
pub struct DeviceStatus {
    pub presence: Presence,
    pub protection: Option<Protection>,
}

impl Default for DeviceStatus {
    fn default() -> Self {
        Self {
            presence: Presence::Unknown,
            protection: None,
        }
    }
}

impl DeviceStatus {
    pub fn can_present(self) -> bool {
        matches!(self.presence, Presence::Active(_) | Presence::Idle)
    }
}

pub struct PresenceClock {
    inactive_since: Option<Instant>,
}

impl PresenceClock {
    pub fn new() -> Self {
        Self {
            inactive_since: None,
        }
    }

    /// An unknown member blocks natural breaks, even when the local Mac is idle.
    pub fn sample<I>(
        &mut self,
        now: Instant,
        local: DeviceStatus,
        peers: I,
    ) -> (Option<u64>, Option<Protection>, bool)
    where
        I: IntoIterator<Item = DeviceStatus>,
        I::IntoIter: Clone,
    {
        let members = std::iter::once(local).chain(peers);
        let active = members
            .clone()
            .filter_map(|m| match m.presence {
                Presence::Active(idle) => Some(idle.min(engine::AWAY_SECS - 1)),
                _ => None,
            })
            .min();
        let unknown = members.clone().any(|m| m.presence == Presence::Unknown);
        let any_participant = members.clone().any(|m| m.presence != Presence::Excluded);
        let protection = members
            .filter(|m| m.can_present() || m.presence == Presence::Locked)
            .filter_map(|m| m.protection)
            .max_by_key(|p| p.priority());
        let idle = if active.is_some() || unknown || !any_participant || protection.is_some() {
            self.inactive_since = None;
            active
        } else {
            let start = *self.inactive_since.get_or_insert(now);
            let seconds = now.duration_since(start).as_secs();
            (seconds >= engine::AWAY_SECS).then_some(seconds)
        };
        (idle, protection, unknown)
    }
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct ReminderRule {
    id: String,
    enabled: bool,
    title: String,
    body: String,
    icon: String,
    interval_mins: u32,
    sticky: bool,
}

impl From<&Reminder> for ReminderRule {
    fn from(r: &Reminder) -> Self {
        Self {
            id: r.id.clone(),
            enabled: r.enabled,
            title: r.title.clone(),
            body: r.body.clone(),
            icon: r.icon.clone(),
            interval_mins: r.interval_mins,
            sticky: r.sticky,
        }
    }
}

impl ReminderRule {
    fn apply(&self, local: Option<&Reminder>) -> Reminder {
        let mut r = local.cloned().unwrap_or_default();
        r.id = self.id.clone();
        r.enabled = self.enabled;
        r.title = self.title.clone();
        r.body = self.body.clone();
        r.icon = self.icon.clone();
        r.interval_mins = self.interval_mins;
        r.sticky = self.sticky;
        r
    }
}

macro_rules! shared_config {
    ($($name:ident: $kind:ty),+ $(,)?) => {
        #[derive(Serialize, Deserialize, Clone)]
        #[serde(deny_unknown_fields)]
        pub struct SharedConfig {
            $( $name: $kind, )+
            posture: ReminderRule,
            blink: ReminderRule,
            custom: Vec<ReminderRule>,
            combine: bool,
            reset_after_break: bool,
        }

        impl SharedConfig {
            pub fn from_settings(s: &Settings) -> Self {
                Self {
                    $( $name: s.$name.clone(), )+
                    posture: ReminderRule::from(&s.wellness.posture),
                    blink: ReminderRule::from(&s.wellness.blink),
                    custom: s.wellness.custom.iter().take(MAX_ACTIVE_CUSTOM_REMINDERS)
                        .map(ReminderRule::from).collect(),
                    combine: s.wellness.combine,
                    reset_after_break: s.wellness.reset_after_break,
                }
            }

            pub fn apply_to(&self, s: &mut Settings) {
                $( s.$name = self.$name.clone(); )+
                s.wellness.posture = self.posture.apply(Some(&s.wellness.posture));
                s.wellness.blink = self.blink.apply(Some(&s.wellness.blink));
                s.wellness.custom = self.custom.iter().map(|r| {
                    r.apply(s.wellness.custom.iter().find(|local| local.id == r.id))
                }).collect();
                s.wellness.combine = self.combine;
                s.wellness.reset_after_break = self.reset_after_break;
            }
        }
    }
}

shared_config! {
    mode: String,
    work_mins: u32,
    break_secs: u32,
    long_enabled: bool,
    long_mins: u32,
    long_every: u32,
    skip_difficulty: String,
    wait_while_typing: bool,
    allow_end_early: bool,
    prebreak_enabled: bool,
    prebreak_secs: u32,
    idle_reset_mins: u32,
    smart: SmartPause,
    office_hours: OfficeHours,
    planned: Vec<PlannedBreak>,
    focus: Focus,
}

impl SharedConfig {
    pub fn validate_settings(settings: &Settings) -> bool {
        let valid_time = |s: &str| chrono::NaiveTime::parse_from_str(s, "%H:%M").is_ok();
        let mut reminder_ids = HashSet::new();
        settings.smart.apps.len() <= 128
            && settings.smart.apps.iter().all(|name| name.len() <= 256)
            && settings.office_hours.days.len() == 7
            && matches!(
                settings.smart.fullscreen_action.as_str(),
                "wait" | "notify" | "show" | "skip"
            )
            && settings.mode.len() <= 64
            && matches!(
                settings.skip_difficulty.as_str(),
                "casual" | "balanced" | "firm" | "hardcore"
            )
            && valid_time(&settings.office_hours.start)
            && valid_time(&settings.office_hours.end)
            && settings.planned.iter().all(|p| {
                p.id.len() <= 128
                    && p.title.len() <= 512
                    && p.icon.len() <= 64
                    && valid_time(&p.time)
                    && p.days.len() == 7
                    && p.duration_mins <= 1440
            })
            && [&settings.wellness.posture, &settings.wellness.blink]
                .into_iter()
                .chain(&settings.wellness.custom)
                .all(|r| {
                    !r.id.is_empty()
                        && r.id.len() <= 128
                        && reminder_ids.insert(&r.id)
                        && r.title.len() <= 512
                        && r.body.len() <= 4096
                        && r.icon.len() <= 64
                })
    }
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Occurrence {
    pub id: u64,
    pub reminder_id: String,
    pub expires_at: i64,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Authority {
    pub group_id: String,
    #[serde(default = "crate::stats::group_time_zone")]
    pub time_zone: String,
    pub host_epoch: u64,
    pub revision: u64,
    pub config_revision: u64,
    pub config: SharedConfig,
    #[serde(default)]
    pub setting_entries: crate::setting_entries::SettingEntries,
    #[serde(default)]
    pub setting_assets: Option<Vec<crate::lan_app::VersionedAsset>>,
    pub saved_at: i64,
    pub engine: Engine,
    /// Whether the host currently requests a heads-up on participating displays.
    /// Older checkpoints did not distinguish a visible heads-up from a snoozed one.
    #[serde(default)]
    pub prebreak_visible: bool,
    pub stats: Stats,
    pub break_id: Option<u64>,
    pub cycle_id: u64,
    pub events: VecDeque<StoredEvent>,
    pub occurrence_seq: u64,
    pub occurrences: Vec<Occurrence>,
    pub actions: VecDeque<StoredAction>,
    #[serde(default)]
    pub work_intervals: VecDeque<WorkInterval>,
    #[serde(default)]
    pub pause_remaining: Option<u64>,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct WorkInterval {
    pub start_utc: i64,
    pub end_utc: i64,
    pub incomplete: bool,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct StoredEvent {
    pub sequence: u64,
    pub time_utc: i64,
    pub kind: String,
    pub occurrence_id: u64,
}

impl Authority {
    pub fn action_result(&self, device_id: &str, request_id: &str) -> Option<ActionResult> {
        self.actions.iter().find(|action| {
            action.device_id == device_id && action.result.request_id == request_id
        }).map(|action| action.result.clone())
    }

    pub fn remember_action(&mut self, device_id: &str, result: &ActionResult) {
        self.actions.push_back(StoredAction {
            device_id: device_id.into(),
            result: result.clone(),
        });
        if self.actions.len() > 512 {
            self.actions.pop_front();
        }
    }


    pub fn update_prebreak(&mut self, effects: &[engine::Effect]) -> bool {
        let previous = self.prebreak_visible;
        for effect in effects {
            match effect {
                engine::Effect::ShowPrebreak => self.prebreak_visible = true,
                engine::Effect::HidePrebreak
                | engine::Effect::StartBreak
                | engine::Effect::EndBreak { .. } => {
                    self.prebreak_visible = false;
                }
                _ => {}
            }
        }
        previous != self.prebreak_visible
    }

    pub fn event(&mut self, kind: &str, occurrence_id: u64) {
        let sequence = self
            .events
            .back()
            .map_or(1, |previous| previous.sequence + 1);
        self.events.push_back(StoredEvent {
            sequence,
            time_utc: engine::now_epoch(),
            kind: kind.into(),
            occurrence_id,
        });
        if self.events.len() > 4_096 {
            self.events.pop_front();
        }
    }

    pub fn record_work(&mut self, start: i64, incomplete: bool) {
        let start = self
            .work_intervals
            .back()
            .map_or(start, |last| start.max(last.end_utc));
        if let Some(interval) = self
            .work_intervals
            .back_mut()
            .filter(|i| i.end_utc == start && i.incomplete == incomplete)
        {
            interval.end_utc += 1;
        } else {
            self.work_intervals.push_back(WorkInterval {
                start_utc: start,
                end_utc: start + 1,
                incomplete,
            });
        }
        let retain_since = start.saturating_sub(400 * 86_400);
        while self
            .work_intervals
            .front()
            .is_some_and(|i| i.end_utc < retain_since)
            || self.work_intervals.len() > 32_768
        {
            self.work_intervals.pop_front();
        }
    }
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Update {
    pub group_id: String,
    pub host_epoch: u64,
    pub revision: u64,
    pub config_revision: u64,
    pub server_time_ms: i64,
    pub snapshot: Snapshot,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cadence: Option<crate::engine::OfflineCadence>,
    pub prebreak: bool,
    pub cycle_id: u64,
    pub peer_sound: bool,
    pub incomplete: bool,
    pub occurrences: Vec<Occurrence>,
    pub sequence: u64,
}

#[derive(Serialize, Deserialize, Clone, Default)]
pub struct History {
    pub group_id: String,
    pub host_epoch: u64,
    pub revision: u64,
    pub time_zone: String,
    #[serde(default)]
    pub report_day: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work_mins: Option<u32>,
    pub stats: Stats,
}

#[derive(Serialize, Deserialize)]
pub struct ActionRequest {
    pub request_id: String,
    pub host_epoch: u64,
    pub cycle_id: u64,
    pub break_id: Option<u64>,
    pub occurrence_id: Option<u64>,
    pub name: String,
    pub arg: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tray_target: Option<TrayActionTarget>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct TrayActionTarget {
    pub phase: String,
    pub next_kind: Option<String>,
}

impl From<&Snapshot> for TrayActionTarget {
    fn from(snapshot: &Snapshot) -> Self {
        Self {
            phase: snapshot.phase.into(),
            next_kind: snapshot.next_break_kind.clone(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone)]
pub struct TrayActionReceipt {
    pub epoch: u64,
    pub cycle_id: u64,
    pub break_id: Option<u64>,
    pub target: TrayActionTarget,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct ActionResult {
    pub request_id: String,
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tray_receipt: Option<TrayActionReceipt>,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct StoredAction {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    device_id: String,
    #[serde(flatten)]
    result: ActionResult,
}

pub fn read<T: serde::de::DeserializeOwned>(path: &Path) -> io::Result<T> {
    serde_json::from_slice(&std::fs::read(path)?).map_err(io::Error::other)
}

pub fn write(path: &Path, value: &impl Serialize) -> io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("missing group data directory"))?;
    std::fs::create_dir_all(parent)?;
    let staged = path.with_extension("tmp");
    let mut file = std::fs::File::create(&staged)?;
    serde_json::to_writer(&mut file, value).map_err(io::Error::other)?;
    file.flush()?;
    file.sync_all()?;
    std::fs::rename(staged, path)?;
    #[cfg(unix)]
    std::fs::File::open(parent)?.sync_all()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_never_counts_toward_natural_rest() {
        let mut clock = PresenceClock::new();
        let idle = DeviceStatus {
            presence: Presence::Idle,
            protection: None,
        };
        let now = Instant::now();
        let later = now + Duration::from_secs(180);
        assert_eq!(
            clock.sample(now, idle, Some(DeviceStatus::default())).0,
            None
        );
        assert_eq!(clock.sample(later, idle, Some(idle)).0, None);
        assert_eq!(
            clock
                .sample(later + Duration::from_secs(60), idle, Some(idle))
                .0,
            Some(60)
        );
    }

    #[test]
    fn either_active_member_counts_one_sample() {
        let mut clock = PresenceClock::new();
        let active = DeviceStatus {
            presence: Presence::Active(1),
            protection: None,
        };
        let idle = DeviceStatus {
            presence: Presence::Idle,
            protection: None,
        };
        let now = Instant::now();
        assert_eq!(clock.sample(now, active, Some(active)).0, Some(1));
        assert_eq!(clock.sample(now, idle, Some(active)).0, Some(1));
        assert!(clock.sample(now, active, Some(DeviceStatus::default())).2);
    }

    #[test]
    fn shared_config_excludes_local_hooks_and_assets() {
        let mut s = Settings::default();
        s.work_mins = 31;
        s.hooks.on_break_start = "local hook".into();
        s.wellness.blink.sound = "file:private".into();
        let cfg = SharedConfig::from_settings(&s);
        assert!(SharedConfig::validate_settings(&s));
        let wire = serde_json::to_string(&cfg).unwrap();
        assert!(!wire.contains("local hook"));
        assert!(!wire.contains("private"));
        let mut local = Settings::default();
        local.hooks.on_break_start = "own hook".into();
        cfg.apply_to(&mut local);
        assert_eq!(local.work_mins, 31);
        assert_eq!(local.hooks.on_break_start, "own hook");
    }

    #[test]
    fn wall_clock_adjustments_do_not_create_overlapping_work_intervals() {
        let mut group = Authority {
            group_id: "test".into(),
            time_zone: "UTC".into(),
            host_epoch: 1,
            revision: 1,
            config_revision: 1,
            config: SharedConfig::from_settings(&Settings::default()),
            setting_entries: Default::default(),
            setting_assets: None,
            saved_at: 100,
            engine: Engine::default(),
            prebreak_visible: false,
            stats: Stats::default(),
            break_id: None,
            cycle_id: 1,
            events: VecDeque::new(),
            occurrence_seq: 0,
            occurrences: Vec::new(),
            actions: VecDeque::new(),
            work_intervals: VecDeque::new(),
            pause_remaining: None,
        };
        group.record_work(100, false);
        group.record_work(101, false);
        group.record_work(50, true);
        assert_eq!(group.work_intervals.len(), 2);
        assert_eq!(
            group.work_intervals[0].end_utc,
            group.work_intervals[1].start_utc
        );
        assert_eq!(
            group.work_intervals[1].end_utc - group.work_intervals[0].start_utc,
            3
        );
    }
}
