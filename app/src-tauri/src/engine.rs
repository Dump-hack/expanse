//! The break scheduler: a small state machine ticked once per second.
//! It never touches windows directly; it returns `Effect`s for lib.rs to apply.

use crate::i18n;
use crate::settings::{Reminder, Settings};
use crate::stats::{group_time_at, DayStats, Stats};
use chrono::{Datelike, Local, TimeZone, Timelike};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

/// Seconds of inactivity after which screen time stops counting.
pub const AWAY_SECS: u64 = 60;
/// How long we will politely wait for typing to stop before a break.
const MAX_TYPING_WAIT: u32 = 30;
/// Seconds the Skip button stays disabled in "balanced" difficulty.
pub const BALANCED_SKIP_DELAY: u64 = 5;
/// Fraction of a break after which "End break" replaces Skip.
const END_EARLY_FRACTION: f64 = 0.7;

#[derive(Debug, Clone)]
pub enum Effect {
    ShowPrebreak,
    HidePrebreak,
    StartBreak,
    EndBreak { delay_ms: u64 },
    ShowReminders(Vec<Reminder>),
    Hook { cmd: String, event: &'static str, kind: String, secs: u64 },
    Lock,
    SaveStats,
    /// A break came due behind a fullscreen app: tell the user quietly, show no window.
    NotifyDue { kind: String, secs: u64 },
    /// A trackpad tap (macOS Force Touch); only emitted when the setting is on.
    Haptic(Haptic),
}

/// The haptic cues that accompany a break.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Haptic {
    /// A soft tap as the break starts.
    Start,
    /// A tick on each of the last few seconds.
    Tick,
    /// A gentle double pulse as the break ends.
    End,
}

/// Seconds before the end of a break that get a countdown tick each.
pub const HAPTIC_TICK_SECS: u64 = 3;

/// Whether a break with `remaining` seconds left should tick (3, 2, 1, never 0:
/// the end has its own pulse). Breaks shorter than the tick window still tick
/// only on the seconds they actually have left.
pub fn haptic_tick_due(remaining: u64) -> bool {
    (1..=HAPTIC_TICK_SECS).contains(&remaining)
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct BreakInfo {
    /// short | long | planned | custom | focus
    pub kind: String,
    pub title: String,
    pub icon: String,
    pub message: String,
    pub total_secs: u64,
    pub elapsed_secs: u64,
}

impl BreakInfo {
    pub fn remaining(&self) -> u64 {
        self.total_secs.saturating_sub(self.elapsed_secs)
    }
}

type Phase = &'static str;

/// Where a running focus session stands (see `Core::start_focus`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct FocusInfo {
    /// 1-based focus period within the session.
    pub cycle: u32,
    pub total: u32,
    /// work | break
    #[serde(deserialize_with = "deserialize_phase")]
    pub phase: Phase,
    pub secs_left: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_secs: Option<u64>,
    /// The current (or upcoming) break is the session's long one.
    pub long: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
struct OfflineExtension {
    seconds: u64,
    previous_total: u64,
}

impl OfflineExtension {
    fn record(&mut self, delay: u64, countdown_total: u64) {
        if self.seconds == 0 {
            self.previous_total = countdown_total;
        }
        self.seconds = self.seconds.saturating_add(delay);
    }

    fn clear_from(&mut self, extended: &mut u64, countdown_total: &mut u64) {
        if self.seconds > 0 {
            *extended = extended.saturating_sub(self.seconds);
            *countdown_total = self.previous_total;
            *self = Self::default();
        }
    }
}

/// Engine-side state of a focus session. The break itself is an ordinary
/// `BreakInfo` of kind "focus", so only the work phase needs a clock here.
#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
pub struct FocusSession {
    pub cycle: u32,
    /// Active screen seconds spent in the current focus period.
    pub work_elapsed: u64,
    /// Length of the work period for this session only (`expanse --focus 25`);
    /// `None` uses the setting.
    pub work_mins: Option<u32>,
    #[serde(default)]
    pub extend_secs: u64,
    #[serde(default)]
    pub countdown_total_secs: u64,
    #[serde(default)]
    offline_extension: OfflineExtension,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Snapshot {
    /// working | break | paused | smart | offhours | away
    #[serde(deserialize_with = "deserialize_phase")]
    pub phase: Phase,
    pub label: String,
    pub work_secs: u64,
    pub interval_secs: u64,
    pub next_break_in: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub countdown_total_secs: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_break_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_break_total_secs: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub can_extend_break: Option<bool>,
    pub next_is_long: bool,
    pub prebreak_secs: u64,
    /// epoch seconds, -1 for "until resumed", absent if not paused
    pub paused_until: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paused_remaining_secs: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pause_total_secs: Option<u64>,
    pub reason: Option<String>,
    #[serde(rename = "break")]
    pub brk: Option<BreakInfo>,
    pub can_skip: bool,
    pub skip_in: u64,
    pub can_end: bool,
    pub skip_difficulty: String,
    /// The break is due but waiting for a pause in typing (up to MAX_TYPING_WAIT seconds).
    pub holding: bool,
    /// Seconds the current due break has been held back by smart pause.
    pub held_secs: u64,
    /// The smart-pause ceiling was hit, so this break is going ahead regardless.
    pub overdue: bool,
    /// A running focus session, if any.
    pub focus: Option<FocusInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub break_id: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sync: Option<crate::lan_app::SyncView>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tray: Option<crate::lan_app::TrayView>,
}

fn deserialize_phase<'de, D>(de: D) -> Result<&'static str, D::Error>
where
    D: serde::Deserializer<'de>,
{
    match String::deserialize(de)?.as_str() {
        "working" => Ok("working"),
        "work" => Ok("work"),
        "break" => Ok("break"),
        "paused" => Ok("paused"),
        "smart" => Ok("smart"),
        "offhours" => Ok("offhours"),
        "away" => Ok("away"),
        _ => Err(serde::de::Error::custom("unknown timer phase")),
    }
}

#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
pub struct Engine {
    pub work_secs: u64,
    pub short_count: u32,
    pub snooze_secs: u64,
    extend_secs: u64,
    countdown_total_secs: u64,
    offline_extension: OfflineExtension,
    pause_total_secs: Option<u64>,
    #[serde(skip)]
    pub(crate) tray_cycle_id: u64,
    pub prebreak_shown: bool,
    #[serde(with = "pause_state")]
    pub pause: Option<Option<i64>>,
    pub brk: Option<BreakInfo>,
    pub smart_reason: Option<String>,
    pub smart_hold_until: i64,
    /// The smart-pause reason was seen on the last tick (false while only the
    /// cool-down after it keeps breaks held).
    pub smart_live: bool,
    /// The current smart-pause reason is a fullscreen app (and nothing else), so the
    /// "when a break is due during fullscreen" choice applies. Set by the ticker.
    pub smart_fullscreen: bool,
    pub away: bool,
    pub offhours: bool,
    pub focus: Option<FocusSession>,
    typing_wait: u32,
    held_secs: u64,
    hold_overdue: bool,
    natural_counted: bool,
    planned_fired: HashSet<String>,
    #[serde(skip_serializing_if = "HashSet::is_empty")]
    pub(crate) planned_clock_skips: HashSet<String>,
    #[serde(skip)]
    planned_clock_sample: Option<(i64, i64)>,
    reminder_elapsed: HashMap<String, u64>,
    pending_reminders: Vec<Reminder>,
    /// Counts reminders shown; `reminder_shown_at[id]` is the count when `id` last showed
    /// (missing: never), so the smallest one has waited longest.
    reminder_seq: u64,
    reminder_shown_at: HashMap<String, u64>,
    msg_index: usize,
    stats_dirty_secs: u32,
    // Work duration at the start of the current shared or offline fallback cycle.
    group_work_mins: Option<u32>,
    break_started_at: Option<i64>,
    pub group_break_presented: bool,
}

/// The scheduler state a paired client needs to continue locally. The view
/// snapshot alone may show the focus timer instead of the eye-break timer.
#[derive(Serialize, Deserialize, Clone)]
pub struct OfflineCadence {
    work_secs: u64,
    work_mins: Option<u32>,
    short_count: u32,
    snooze_secs: u64,
    #[serde(default)]
    extend_secs: u64,
    #[serde(default)]
    countdown_total_secs: u64,
    #[serde(default)]
    offline_extension: OfflineExtension,
    #[serde(default)]
    pause_total_secs: Option<u64>,
    prebreak_shown: bool,
    focus: Option<FocusSession>,
    #[serde(with = "pause_state")]
    pause_remaining: Option<Option<i64>>,
    time_zone: Option<String>,
    planned_fired: HashSet<String>,
    #[serde(default, skip_serializing_if = "HashSet::is_empty")]
    planned_clock_skips: HashSet<String>,
    reminder_elapsed: HashMap<String, u64>,
    #[serde(default)]
    typing_wait: u32,
    #[serde(default)]
    natural_counted: bool,
    #[serde(default)]
    reminder_seq: u64,
    #[serde(default)]
    reminder_shown_at: HashMap<String, u64>,
}

mod pause_state {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<S>(value: &Option<Option<i64>>, ser: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        value.map(|until| (until,)).serialize(ser)
    }

    pub fn deserialize<'de, D>(de: D) -> Result<Option<Option<i64>>, D::Error>
    where
        D: Deserializer<'de>,
    {
        Ok(Option::<(Option<i64>,)>::deserialize(de)?.map(|(until,)| until))
    }
}

/// A snapshot older than this is ignored on startup (the gap counts as a break).
pub const RESTORE_MAX_AGE_SECS: i64 = 10 * 60;

/// The small part of the engine worth surviving a restart, kept in `state.json`.
/// Never describes an active break: those are saved as a fresh countdown.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct SavedState {
    pub saved_at: i64,
    pub work_secs: u64,
    pub snooze_secs: u64,
    pub extend_secs: u64,
    pub countdown_total_secs: u64,
    pub pause_total_secs: Option<u64>,
    pub focus: Option<FocusSession>,
    pub short_count: u32,
    pub paused: bool,
    /// Epoch seconds the pause ends; `None` with `paused` means "until resumed".
    pub pause_until: Option<i64>,
    pub reminder_elapsed: HashMap<String, u64>,
    pub held_secs: u64,
    pub hold_overdue: bool,
}

impl SavedState {
    pub fn load(path: &std::path::Path) -> Option<Self> {
        serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
    }

    pub fn save(&self, path: &std::path::Path) {
        let _ = self.try_save(path);
    }

    pub fn try_save(&self, path: &std::path::Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let bytes = serde_json::to_vec(self)?;
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, bytes)?;
        std::fs::rename(tmp, path)
    }
}

pub(crate) struct TickIdle {
    pub(crate) input: Option<u64>,
    pub(crate) effective: Option<u64>,
    pub(crate) natural: Option<u64>,
}

impl TickIdle {
    pub(crate) fn from_input(input: Option<u64>) -> Self {
        Self { input, effective: input, natural: input }
    }
}

pub struct Core {
    pub settings: Settings,
    pub stats: Stats,
    pub e: Engine,
    pub group_zone: Option<String>,
    pub group_now: Option<i64>,
    offline_schedule_zone: Option<String>,
    using_offline_cadence: bool,
    inherited_break_deadline: Option<Instant>,
}

fn parse_hm(s: &str) -> Option<u32> {
    let (h, m) = s.split_once(':')?;
    Some(h.trim().parse::<u32>().ok()? * 60 + m.trim().parse::<u32>().ok()?)
}

impl Core {
    pub fn new(settings: Settings, stats: Stats) -> Self {
        Self {
            settings,
            stats,
            e: Engine::default(),
            group_zone: None,
            group_now: None,
            offline_schedule_zone: None,
            using_offline_cadence: false,
            inherited_break_deadline: None,
        }
    }

    pub fn offline_cadence(&self) -> OfflineCadence {
        let day = self.schedule_time(now_epoch()).format("%Y-%m-%d").to_string();
        OfflineCadence {
            work_secs: self.e.work_secs,
            work_mins: Some(self.e.group_work_mins.unwrap_or(self.settings.work_mins)),
            short_count: self.e.short_count,
            snooze_secs: self.e.snooze_secs,
            extend_secs: self.e.extend_secs,
            countdown_total_secs: self.e.countdown_total_secs,
            offline_extension: self.e.offline_extension.clone(),
            pause_total_secs: self.e.pause_total_secs,
            prebreak_shown: self.e.prebreak_shown,
            focus: self.e.focus.clone(),
            pause_remaining: self.e.pause.map(|until| {
                until.map(|t| t.saturating_sub(self.clock_now()).max(0))
            }),
            time_zone: self.offline_schedule_zone.clone().or_else(|| self.group_zone.clone()),
            planned_fired: self.e.planned_fired.iter()
                .filter(|key| key.rsplit_once('@').is_some_and(|(_, date)| date == day))
                .cloned().collect(),
            planned_clock_skips: self.e.planned_clock_skips.clone(),
            reminder_elapsed: self.e.reminder_elapsed.clone(),
            typing_wait: self.e.typing_wait,
            natural_counted: self.e.natural_counted,
            reminder_seq: self.e.reminder_seq,
            reminder_shown_at: self.e.reminder_shown_at.clone(),
        }
    }

    pub fn resume_offline(
        &mut self,
        cadence: Option<&OfflineCadence>,
        snapshot: &Snapshot,
        server_time_ms: i64,
        elapsed: Duration,
    ) {
        let local_wall = now_epoch();
        self.using_offline_cadence = true;
        self.e.group_work_mins = Some(cadence.and_then(|c| c.work_mins).unwrap_or(self.settings.work_mins));
        let pause_remaining = if let Some(cadence) = cadence {
            self.e.work_secs = cadence.work_secs;
            self.e.short_count = cadence.short_count;
            self.e.snooze_secs = cadence.snooze_secs;
            self.e.extend_secs = cadence.extend_secs;
            self.e.countdown_total_secs = cadence.countdown_total_secs;
            self.e.offline_extension = cadence.offline_extension.clone();
            self.e.pause_total_secs = cadence.pause_total_secs;
            self.e.prebreak_shown = cadence.prebreak_shown;
            self.e.focus = cadence.focus.clone();
            self.offline_schedule_zone = cadence.time_zone.clone();
            self.e.planned_fired.clone_from(&cadence.planned_fired);
            self.e.planned_clock_skips.clone_from(&cadence.planned_clock_skips);
            self.e.reminder_elapsed.clone_from(&cadence.reminder_elapsed);
            self.e.typing_wait = cadence.typing_wait;
            self.e.natural_counted = cadence.natural_counted;
            self.e.reminder_seq = cadence.reminder_seq;
            self.e.reminder_shown_at.clone_from(&cadence.reminder_shown_at);
            cadence.pause_remaining
        } else {
            // A previously paired host may not send the optional cadence yet.
            self.e.work_secs = snapshot.work_secs;
            self.e.extend_secs = 0;
            self.e.countdown_total_secs = 0;
            self.e.offline_extension = OfflineExtension::default();
            self.e.pause_total_secs = snapshot.pause_total_secs;
            self.e.snooze_secs = snapshot.interval_secs.saturating_sub(self.interval_secs());
            self.e.short_count = if snapshot.next_is_long { self.settings.long_every.max(1) } else { 0 };
            self.e.focus = snapshot.focus.as_ref().map(|focus| FocusSession {
                cycle: focus.cycle,
                work_elapsed: if focus.phase == "work" {
                    self.focus_work_secs().saturating_sub(focus.secs_left)
                } else {
                    self.focus_work_secs()
                },
                ..FocusSession::default()
            });
            snapshot.paused_until.map(|deadline| {
                (deadline != -1).then(|| deadline.saturating_sub(server_time_ms.div_euclid(1_000)).max(0))
            })
        };
        self.e.pause = match pause_remaining {
            Some(None) => Some(None),
            Some(Some(seconds)) => {
                let left = Duration::from_secs(seconds.max(0) as u64).saturating_sub(elapsed);
                (!left.is_zero()).then(|| Some(local_wall.saturating_add(remaining_secs(left) as i64)))
            }
            None => None,
        };
        if !matches!(self.e.pause, Some(Some(_))) {
            self.e.pause_total_secs = None;
        }
        self.e.held_secs = snapshot.held_secs;
        self.e.hold_overdue = snapshot.overdue;
        self.e.away = snapshot.phase == "away";
        self.e.offhours = snapshot.phase == "offhours";

        if let Some(mut brk) = snapshot.brk.clone() {
            let now = Instant::now();
            let left = Duration::from_secs(brk.remaining()).saturating_sub(elapsed);
            self.inherited_break_deadline = Some(now.checked_add(left).unwrap_or(now));
            brk.elapsed_secs = brk.total_secs.saturating_sub(remaining_secs(left));
            if brk.message.is_empty() {
                brk.message = self.next_message();
            }
            self.e.brk = Some(brk);
            if left.is_zero() {
                self.finish_break(true, &mut Vec::new());
            }
        }
    }

    pub fn offline_break_is_inherited(&self) -> bool {
        self.inherited_break_deadline.is_some()
    }

    pub fn continue_observed_work(&mut self, snapshot: &Snapshot, seconds: u64) {
        if seconds == 0 || snapshot.phase != "working" || snapshot.holding || snapshot.next_break_in <= 0 {
            return;
        }
        let step = seconds.min(snapshot.next_break_in as u64);
        self.e.work_secs = self.e.work_secs.saturating_add(step);
        if let Some(focus) = &mut self.e.focus {
            focus.work_elapsed = focus.work_elapsed.saturating_add(step);
        }
        for reminder in self.settings.all_reminders().into_iter()
            .filter(|reminder| reminder.enabled && reminder.interval_mins > 0) {
            let elapsed = self.e.reminder_elapsed.entry(reminder.id.clone()).or_default();
            *elapsed = elapsed.saturating_add(step);
        }
    }

    pub fn rejoin_as_host(&self, zone: String, group_now: i64, stats: Stats) -> Self {
        let mut next = Self::new(self.settings.clone(), stats);
        next.group_zone = Some(zone);
        next.group_now = Some(group_now);
        next.e = self.e.clone();
        // Carry effective local activity back into the group's existing cadence.
        // Extensions submitted while offline were never confirmed for the group.
        next.e.offline_extension.clear_from(
            &mut next.e.extend_secs,
            &mut next.e.countdown_total_secs,
        );
        if let Some(focus) = &mut next.e.focus {
            focus.offline_extension.clear_from(
                &mut focus.extend_secs,
                &mut focus.countdown_total_secs,
            );
        }
        next.e.pause = self.e.pause.map(|until| {
            until.map(|deadline| group_now + deadline.saturating_sub(self.clock_now()).max(0))
        });
        next.e.smart_hold_until = group_now + self.e.smart_hold_until.saturating_sub(self.clock_now()).max(0);
        next.e.group_break_presented = false;
        next.e.stats_dirty_secs = 0;
        next.e.break_started_at = next.e.brk.as_mut().map(|brk| {
            if let Some(deadline) = self.inherited_break_deadline {
                brk.elapsed_secs = brk.total_secs.saturating_sub(remaining_secs(
                    deadline.saturating_duration_since(Instant::now())));
            }
            now_epoch().saturating_sub(brk.elapsed_secs as i64)
        });
        if next.e.brk.as_ref().is_some_and(|brk| brk.remaining() == 0) {
            next.finish_break(true, &mut Vec::new());
        }
        next
    }

    pub fn restore_offline_checkpoint(
        &mut self,
        cadence: &OfflineCadence,
        snapshot: &Snapshot,
        saved_ms: i64,
        elapsed: Duration,
        inherited: bool,
    ) {
        if inherited || snapshot.brk.is_none() {
            self.resume_offline(Some(cadence), snapshot, saved_ms, elapsed);
            return;
        }

        // An interrupted local break follows the standalone restart rule. It
        // resumes with a fresh work countdown and contributes no completion.
        let mut snapshot = snapshot.clone();
        snapshot.brk = None;
        self.resume_offline(Some(cadence), &snapshot, saved_ms, elapsed);
        self.reset_work_countdown();
        self.reset_reminders_after_break();
        self.e.group_work_mins = Some(self.settings.work_mins);
        self.e.prebreak_shown = false;
        self.reset_hold();
        if let Some(focus) = &mut self.e.focus {
            focus.work_elapsed = 0;
            focus.extend_secs = 0;
            focus.countdown_total_secs = 0;
            focus.offline_extension = OfflineExtension::default();
        }
    }

    /// Snapshot of the countdown for `state.json`.
    pub fn saved_state(&self) -> SavedState {
        // A break in progress is saved as already done: a restart mid-break
        // shouldn't resume the break or leave a full countdown behind.
        let resting = self.e.brk.is_some();
        SavedState {
            saved_at: now_epoch(),
            work_secs: if resting { 0 } else { self.e.work_secs },
            snooze_secs: if resting { 0 } else { self.e.snooze_secs },
            extend_secs: if resting { 0 } else { self.e.extend_secs },
            countdown_total_secs: if resting { 0 } else { self.e.countdown_total_secs },
            pause_total_secs: self.e.pause_total_secs,
            focus: self.e.focus.as_ref()
                .filter(|focus| !resting && (focus.extend_secs > 0 || self.e.extend_secs > 0 || self.e.pause.is_some()))
                .cloned(),
            short_count: self.e.short_count,
            paused: self.e.pause.is_some(),
            pause_until: self.e.pause.flatten(),
            reminder_elapsed: if resting && self.settings.wellness.reset_after_break {
                HashMap::new()
            } else {
                self.e.reminder_elapsed.clone()
            },
            held_secs: self.e.held_secs,
            hold_overdue: self.e.hold_overdue,
        }
    }

    /// Restore a snapshot at startup. Returns false when it was too old (or from
    /// the future) and the engine starts fresh. The time since the snapshot counts
    /// as away: it is not added to the countdown, and if it is at least the
    /// idle-reset threshold it counts as a natural break.
    pub fn restore(&mut self, saved: &SavedState, now: i64) -> bool {
        if now < saved.saved_at {
            return false;
        }
        // Only the time after a saved pause expires counts toward away and idle limits.
        let away_since = if saved.paused {
            saved.pause_until.unwrap_or(now).max(saved.saved_at)
        } else {
            saved.saved_at
        };
        let gap = now.saturating_sub(away_since).max(0);
        if gap >= RESTORE_MAX_AGE_SECS {
            return false;
        }
        self.e.short_count = saved.short_count;
        self.e.reminder_elapsed = saved.reminder_elapsed.clone();
        let reset_after = self.settings.idle_reset_mins.max(1) as i64 * 60;
        if gap >= reset_after {
            if saved.work_secs > 0 {
                self.stats.today().natural_breaks += 1;
            }
            self.e.natural_counted = true;
            self.reset_reminders_after_break();
        } else {
            self.e.work_secs = saved.work_secs;
            self.e.snooze_secs = saved.snooze_secs;
            self.e.extend_secs = saved.extend_secs;
            self.e.countdown_total_secs = saved.countdown_total_secs;
            self.e.focus = saved.focus.clone();
            self.e.held_secs = saved.held_secs;
            self.e.hold_overdue = saved.hold_overdue;
        }
        if saved.paused {
            match saved.pause_until {
                None => self.e.pause = Some(None),
                Some(t) if t > now => {
                    self.e.pause = Some(Some(t));
                    self.e.pause_total_secs = saved.pause_total_secs;
                }
                Some(_) => {}
            }
        }
        true
    }

    pub fn interval_secs(&self) -> u64 {
        let base = self.e.group_work_mins.unwrap_or(self.settings.work_mins).max(1) as u64 * 60;
        base.saturating_add(self.e.snooze_secs).saturating_add(self.e.extend_secs)
    }

    fn next_is_long(&self) -> bool {
        self.settings.long_enabled && self.e.short_count >= self.settings.long_every.max(1)
    }

    fn focus_total(&self) -> u32 {
        self.settings.focus.long_every.max(1)
    }

    fn focus_work_secs(&self) -> u64 {
        let mins = self.e.focus.as_ref().and_then(|f| f.work_mins).unwrap_or(self.settings.focus.work_mins);
        let base = mins.max(1) as u64 * 60;
        base.saturating_add(self.e.focus.as_ref().map_or(0, |focus| focus.extend_secs))
    }

    /// Seconds until the next break and whether it is a focus break.
    ///
    /// During a focus session an eye break that would land within the merge window of
    /// the focus break (or is due while one is that close) is folded into it, so the
    /// focus break is reported instead and the eye break is never started on its own.
    /// (The merge-window idea comes from EyePomo, which has no license: idea only.)
    fn next_break(&self) -> (i64, bool) {
        let eye = signed_remaining(self.interval_secs(), self.e.work_secs);
        let focus = match (&self.e.focus, &self.e.brk) {
            (Some(f), None) => Some(signed_remaining(self.focus_work_secs(), f.work_elapsed)),
            _ => None,
        };
        match focus {
            Some(f) if f <= eye.max(0).saturating_add(self.settings.focus.merge_window_mins as i64 * 60) => (f, true),
            _ => (eye, false),
        }
    }

    fn scheduled_break_duration(&self, focus: bool, long: bool) -> u64 {
        match (focus, long) {
            (true, true) => self.settings.focus.long_break_mins.max(1) as u64 * 60,
            (true, false) => self.settings.focus.break_mins.max(1) as u64 * 60,
            (false, true) => self.settings.long_mins.max(1) as u64 * 60,
            (false, false) => self.settings.break_secs.max(5) as u64,
        }
    }

    fn next_break_is_long(&self, focus_next: bool) -> bool {
        if focus_next {
            self.e.focus.as_ref().is_some_and(|f| f.cycle >= self.focus_total())
        } else {
            self.next_is_long()
        }
    }

    fn countdown_total(&self, focus_next: bool) -> u64 {
        if let Some(focus) = self.e.focus.as_ref().filter(|_| focus_next) {
            if focus.countdown_total_secs > 0 {
                return focus.countdown_total_secs;
            }
            return self.focus_work_secs();
        }
        if self.e.countdown_total_secs > 0 {
            return self.e.countdown_total_secs;
        }
        self.interval_secs()
    }

    pub fn can_extend_break(&self) -> bool {
        self.can_extend_deadline(self.next_break().0)
    }

    fn can_extend_deadline(&self, remaining: i64) -> bool {
        self.e.brk.is_none()
            && self.e.pause.is_none()
            && !self.e.away
            && !self.e.offhours
            && self.e.smart_reason.is_none()
            && self.settings.skip_difficulty != "hardcore"
            && remaining > 0
    }

    pub fn extend_break_countdown(&mut self, mins: i64) -> Vec<Effect> {
        let (remaining, focus_next) = self.next_break();
        if !matches!(mins, 1 | 5 | 15) || !self.can_extend_deadline(remaining) {
            return Vec::new();
        }

        let target = remaining.saturating_add(mins * 60);
        if focus_next {
            self.extend_merged_focus_to(target);
        } else {
            self.extend_eye_by(target - remaining);
            // Tray extensions preserve the selected break type.
            let merge_window = self.settings.focus.merge_window_mins as i64 * 60;
            self.extend_focus_to(target.saturating_add(merge_window).saturating_add(1));
        }
        let mut effects = Vec::new();
        if target > self.settings.prebreak_secs as i64 {
            self.hide_prebreak(&mut effects);
        }
        effects
    }

    fn extend_merged_focus_to(&mut self, target: i64) {
        self.extend_focus_to(target);
        // Keep an earlier eye break inside the merge window. An overdue one
        // already merges when the target itself is within the window.
        let merge_window = self.settings.focus.merge_window_mins as i64 * 60;
        if target > merge_window {
            let eye_remaining = signed_remaining(self.interval_secs(), self.e.work_secs);
            self.extend_eye_by((target - merge_window).saturating_sub(eye_remaining));
        }
    }

    fn extend_focus_to(&mut self, target: i64) {
        let total = self.focus_work_secs();
        let display_total = self.countdown_total(true);
        let Some(focus) = &mut self.e.focus else { return };
        let remaining = signed_remaining(total, focus.work_elapsed);
        if target <= remaining {
            return;
        }
        let delay = target.saturating_sub(remaining) as u64;
        if self.using_offline_cadence {
            focus.offline_extension.record(delay, focus.countdown_total_secs);
        }
        focus.extend_secs = focus.extend_secs.saturating_add(delay);
        focus.countdown_total_secs = display_total.max(target as u64);
    }

    fn extend_eye_by(&mut self, delay: i64) {
        if delay > 0 {
            let previous_total = self.countdown_total(false);
            let remaining = signed_remaining(self.interval_secs(), self.e.work_secs);
            if self.using_offline_cadence {
                self.e.offline_extension.record(delay as u64, self.e.countdown_total_secs);
            }
            self.e.extend_secs = self.e.extend_secs.saturating_add(delay as u64);
            self.e.countdown_total_secs = previous_total.max(remaining.saturating_add(delay).max(0) as u64);
        }
    }

    fn advance_tray_cycle(&mut self) {
        self.e.tray_cycle_id = self.e.tray_cycle_id.wrapping_add(1);
    }

    fn reset_work_countdown(&mut self) {
        self.e.work_secs = 0;
        self.e.snooze_secs = 0;
        self.e.extend_secs = 0;
        self.e.countdown_total_secs = 0;
        self.e.offline_extension = OfflineExtension::default();
    }

    pub fn reset_timer(&mut self) -> Vec<Effect> {
        self.advance_tray_cycle();
        if !self.next_break().1 {
            self.reset_hold();
        }
        self.reset_work_countdown();
        self.e.prebreak_shown = false;
        vec![Effect::HidePrebreak]
    }

    fn in_office_hours(&self) -> bool {
        let oh = &self.settings.office_hours;
        if !oh.enabled {
            return true;
        }
        let now = self.schedule_time(now_epoch());
        let wd = now.weekday().num_days_from_monday() as usize;
        if !oh.days.get(wd).copied().unwrap_or(false) {
            return false;
        }
        let mins = now.hour() * 60 + now.minute();
        match (parse_hm(&oh.start), parse_hm(&oh.end)) {
            (Some(s), Some(e)) if s < e => mins >= s && mins < e,
            (Some(s), Some(e)) if s > e => mins >= s || mins < e, // overnight
            _ => true,
        }
    }

    fn clock_now(&self) -> i64 {
        self.group_now.unwrap_or_else(now_epoch)
    }

    fn calendar_time(&self, seconds: i64) -> chrono::DateTime<chrono::FixedOffset> {
        match &self.group_zone {
            Some(zone) => group_time_at(zone, seconds),
            None => Local.timestamp_opt(seconds, 0).single().unwrap_or_else(Local::now).fixed_offset(),
        }
    }

    fn schedule_time(&self, seconds: i64) -> chrono::DateTime<chrono::FixedOffset> {
        self.offline_schedule_zone.as_ref().map_or_else(|| self.calendar_time(seconds), |zone| group_time_at(zone, seconds))
    }

    fn date_key(&self, seconds: i64) -> String {
        self.calendar_time(seconds).format("%Y-%m-%d").to_string()
    }

    fn day_at(&mut self, seconds: i64) -> &mut DayStats {
        self.stats.on_date(self.date_key(seconds))
    }

    // ------------------------------------------------------------ snapshot

    pub fn snapshot(&self) -> Snapshot {
        let interval = self.interval_secs();
        let (can_skip, skip_in, can_end) = self.skip_rules();
        let phase = if self.e.brk.is_some() {
            "break"
        } else if self.e.pause.is_some() {
            "paused"
        } else if self.e.offhours {
            "offhours"
        } else if self.e.smart_reason.is_some() {
            "smart"
        } else if self.e.away {
            "away"
        } else {
            "working"
        };
        let (next_in, next_focus) = self.next_break();
        let next_long = self.next_break_is_long(next_focus);
        let focus = self.e.focus.as_ref().map(|f| {
            let on_break = self.e.brk.as_ref().filter(|b| b.kind == "focus");
            FocusInfo {
                cycle: f.cycle.min(self.focus_total()),
                total: self.focus_total(),
                phase: if on_break.is_some() { "break" } else { "work" },
                secs_left: match on_break {
                    Some(b) => b.remaining(),
                    None => self.focus_work_secs().saturating_sub(f.work_elapsed),
                },
                total_secs: Some(on_break.map_or_else(|| self.focus_work_secs(), |brk| brk.total_secs)),
                long: f.cycle >= self.focus_total(),
            }
        });
        let lang = i18n::resolve(&self.settings.language);
        let tr = |key: &str, vars: &[(&str, &str)]| i18n::tr(lang, key, vars);
        let label = match phase {
            "break" => {
                let r = self.e.brk.as_ref().map(|b| b.remaining()).unwrap_or(0);
                tr("On a break — {t}", &[("t", &fmt_dur(r))])
            }
            "paused" => match self.e.pause {
                Some(Some(t)) => {
                    let left = (t - self.clock_now()).max(0) as u64;
                    tr("Paused — resumes in {t}", &[("t", &fmt_dur(left))])
                }
                _ => tr("Paused", &[]),
            },
            "offhours" => tr("Outside office hours", &[]),
            // the reason is already translated where it's detected (lib.rs)
            "smart" => self.hold_label(next_in, &tr),
            "away" => tr("You're away — timer on hold", &[]),
            _ => {
                if next_in <= 0 {
                    tr("Break starting soon", &[])
                } else if next_long {
                    tr("Next long break in {t}", &[("t", &fmt_dur(next_in as u64))])
                } else {
                    tr("Next break in {t}", &[("t", &fmt_dur(next_in as u64))])
                }
            }
        };
        Snapshot {
            phase,
            label,
            // The ring on the Today page follows whichever break is next.
            work_secs: match (&self.e.focus, next_focus) {
                (Some(f), true) => f.work_elapsed,
                _ => self.e.work_secs,
            },
            interval_secs: if next_focus { self.focus_work_secs() } else { interval },
            next_break_in: next_in,
            countdown_total_secs: Some(self.countdown_total(next_focus)),
            next_break_kind: Some(match (next_focus, next_long) {
                (true, true) => "focus_long",
                (true, false) => "focus",
                (false, true) => "long",
                (false, false) => "short",
            }.into()),
            next_break_total_secs: Some(self.scheduled_break_duration(next_focus, next_long)),
            can_extend_break: Some(self.can_extend_deadline(next_in)),
            next_is_long: next_long,
            prebreak_secs: self.settings.prebreak_secs as u64,
            paused_until: self.e.pause.map(|p| p.map_or(-1, |t| {
                self.group_now.map_or(t, |now| now_epoch() + (t - now).max(0))
            })),
            paused_remaining_secs: self.e.pause.flatten().map(|t| t.saturating_sub(self.clock_now()).max(0) as u64),
            pause_total_secs: self.e.pause.flatten().and(self.e.pause_total_secs),
            reason: self.e.smart_reason.clone(),
            brk: self.e.brk.clone(),
            can_skip,
            skip_in,
            can_end,
            skip_difficulty: self.settings.skip_difficulty.clone(),
            held_secs: self.e.held_secs,
            overdue: self.e.hold_overdue,
            focus,
            holding: self.e.brk.is_none() && next_in <= 0 && self.e.typing_wait > 0,
            break_id: None,
            sync: None,
            tray: None,
        }
    }

    /// What smart pause is doing, in words: what holds the break and, once the break is
    /// due, when it will start (after the cool-down, or at the hold limit at the latest).
    fn hold_label(&self, next_in: i64, tr: &dyn Fn(&str, &[(&str, &str)]) -> String) -> String {
        let reason = self.e.smart_reason.clone().unwrap_or_default();
        let now = self.clock_now();
        if !self.e.smart_live {
            // the activity ended; only the cool-down is left
            let left = (self.e.smart_hold_until - now).max(0) as u64;
            return if next_in <= 0 {
                tr("Break in {t} — the hold is over", &[("t", &fmt_wait(left, tr))])
            } else {
                tr("Holding breaks — {reason}", &[("reason", &reason)])
            };
        }
        if next_in > 0 {
            return tr("Holding breaks — {reason}", &[("reason", &reason)]);
        }
        let mut label = tr("Break due — waiting while {reason}.", &[("reason", &reason)]);
        let cd = self.settings.smart.cooldown_secs as u64;
        label.push(' ');
        label.push_str(&if cd > 0 {
            tr("It starts {t} after that.", &[("t", &fmt_wait(cd, tr))])
        } else {
            tr("It starts right after.", &[])
        });
        let max = self.settings.smart.max_hold_mins as u64 * 60;
        if max > 0 && self.e.held_secs < max {
            label.push(' ');
            label.push_str(&tr("At the latest in {t}.", &[("t", &fmt_wait(max - self.e.held_secs, tr))]));
        }
        label
    }

    /// (can_skip, seconds until skip unlocks, can_end_early)
    fn skip_rules(&self) -> (bool, u64, bool) {
        let Some(b) = &self.e.brk else {
            return (self.settings.skip_difficulty != "hardcore", 0, false);
        };
        let deliberate = b.kind == "planned" || b.kind == "custom";
        let near_done = self.settings.allow_end_early
            && b.elapsed_secs as f64 >= b.total_secs as f64 * END_EARLY_FRACTION;
        if deliberate {
            return (false, 0, true);
        }
        if near_done {
            return (false, 0, true);
        }
        match self.settings.skip_difficulty.as_str() {
            "casual" => (true, 0, false),
            "hardcore" => (false, 0, false),
            // Firm: skippable at once, but the break screen makes you hold the button (see skip_inner).
            "firm" => (true, 0, false),
            _ => {
                let wait = BALANCED_SKIP_DELAY.saturating_sub(b.elapsed_secs);
                (wait == 0, wait, false)
            }
        }
    }

    // ---------------------------------------------------------------- tick

    pub fn tick(&mut self, idle: u64, smart: Option<String>) -> Vec<Effect> {
        self.tick_inner(TickIdle::from_input(Some(idle)), smart, now_epoch(), None, 1, None)
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn tick_with_idle(&mut self, idle: TickIdle, smart: Option<String>) -> Vec<Effect> {
        self.tick_inner(idle, smart, now_epoch(), None, 1, None)
    }

    #[cfg(test)]
    pub fn tick_group(&mut self, idle: Option<u64>, smart: Option<String>, monotonic_time: i64, break_step: u64) -> Vec<Effect> {
        self.tick_group_at(idle, smart, monotonic_time, break_step, now_epoch(), Some(monotonic_time))
    }

    pub fn tick_group_at(
        &mut self,
        idle: Option<u64>,
        smart: Option<String>,
        monotonic_time: i64,
        break_step: u64,
        end_utc: i64,
        planned_clock_secs: Option<i64>,
    ) -> Vec<Effect> {
        self.group_now = Some(monotonic_time);
        self.tick_inner(
            TickIdle::from_input(idle),
            smart,
            monotonic_time,
            Some(end_utc),
            break_step,
            planned_clock_secs,
        )
    }

    fn tick_inner(
        &mut self,
        idle: TickIdle,
        smart: Option<String>,
        now: i64,
        group_end_utc: Option<i64>,
        break_step: u64,
        planned_clock_secs: Option<i64>,
    ) -> Vec<Effect> {
        let group = group_end_utc.is_some();
        let mut fx = Vec::new();
        let schedule_wall = group_end_utc.or_else(|| self.using_offline_cadence.then_some(now));
        if let Some(wall) = schedule_wall {
            self.observe_planned_clock(wall, planned_clock_secs);
        }

        if self.e.work_secs == 0 && self.e.brk.is_none() {
            let work_mins = (group || self.using_offline_cadence).then_some(self.settings.work_mins);
            #[cfg(debug_assertions)]
            if let (Some(previous), Some(current)) = (self.e.group_work_mins, work_mins) {
                if previous != current {
                    let mode = if group { "shared" } else { "offline" };
                    super::log_info!("lan state: work_cycle_duration_applied mode={mode} previous_work_mins={previous} work_mins={current}");
                }
            }
            self.e.group_work_mins = work_mins;
        }
        // Smart pause with a cool-down after the activity ends.
        match smart {
            Some(r) => {
                self.e.smart_reason = Some(r);
                self.e.smart_live = true;
                self.e.smart_hold_until = now + self.settings.smart.cooldown_secs as i64;
            }
            None if now < self.e.smart_hold_until && self.e.smart_reason.is_some() => {
                self.e.smart_live = false;
            }
            None => {
                self.e.smart_reason = None;
                self.e.smart_live = false;
                if !self.e.hold_overdue {
                    self.e.held_secs = 0;
                }
            }
        }

        // Breaks always run down, whatever else happens.
        if let Some(b) = &mut self.e.brk {
            if let Some(deadline) = self.inherited_break_deadline {
                let left = remaining_secs(deadline.saturating_duration_since(Instant::now()));
                b.elapsed_secs = b.total_secs.saturating_sub(left);
                if left == 0 {
                    self.finish_break(true, &mut fx);
                }
                return fx;
            }
            let step = break_step.min(b.remaining());
            b.elapsed_secs += step;
            let remaining = b.remaining();
            if let Some(wall) = group_end_utc.filter(|_| self.e.group_break_presented && step > 0 && break_step <= 3) {
                for second in 0..step as i64 {
                    self.day_at(wall - second - 1).rest_secs += 1;
                }
            }
            if remaining == 0 {
                self.finish_break(true, &mut fx);
            } else if self.settings.haptics && haptic_tick_due(remaining) {
                fx.push(Effect::Haptic(Haptic::Tick));
            }
            if !group && !self.settings.wellness.reset_after_break {
                // Continuous local reminders count the last second of rest too.
                self.advance_reminders();
                if remaining == 0 {
                    self.show_pending_reminders(&mut fx);
                }
            }
            return fx;
        }

        // Manual pause.
        if let Some(until) = self.e.pause {
            match until {
                Some(t) if now >= t => self.resume(),
                _ => {
                    self.hide_prebreak(&mut fx);
                    return fx;
                }
            }
        }

        self.e.offhours = !self.in_office_hours();
        if self.e.offhours {
            self.hide_prebreak(&mut fx);
            return fx;
        }

        // Planned breaks (lunch, a walk...) fire at their time of day.
        if self.e.smart_reason.is_none() || self.fullscreen_action() == Some("show") {
            if let Some(p) = self.due_planned(schedule_wall.unwrap_or_else(now_epoch)) {
                self.start_break_with(
                    "planned",
                    p.title.clone(),
                    p.icon.clone(),
                    p.duration_mins.max(1) as u64 * 60,
                    &mut fx,
                );
                return fx;
            }
        }

        // Idle handling: away for long enough counts as a natural break.
        let reset_after = self.settings.idle_reset_mins.max(1) as u64 * 60;
        if idle.natural.is_some_and(|seconds| seconds >= reset_after)
            && !(group && self.e.smart_reason.is_some())
        {
            if !self.e.natural_counted && self.e.work_secs > 0 {
                self.e.natural_counted = true;
                self.day_at(now_epoch()).natural_breaks += 1;
                fx.push(Effect::SaveStats);
            }
            if self.e.work_secs > 0 || self.e.snooze_secs > 0 || self.e.extend_secs > 0 {
                self.advance_tray_cycle();
            }
            self.reset_work_countdown();
            self.reset_reminders_after_break();
            self.reset_hold();
            self.e.away = true;
            self.hide_prebreak(&mut fx);
            return fx;
        }
        self.e.away = idle.effective.unwrap_or(AWAY_SECS) >= AWAY_SECS;
        if self.e.away {
            if group || idle.effective.is_none() {
                self.hide_prebreak(&mut fx);
            }
            return fx;
        }
        self.e.natural_counted = false;

        // Active screen time.
        self.e.work_secs += 1;
        {
            let work = self.e.work_secs;
            // Group work intervals are half-open: the second ending at midnight belongs to yesterday.
            let day = self.day_at(group_end_utc.map_or_else(now_epoch, |end| end - 1));
            day.screen_secs += 1;
            day.longest_stretch_secs = day.longest_stretch_secs.max(work);
        }
        self.e.stats_dirty_secs += 1;
        if self.e.stats_dirty_secs >= 60 {
            self.e.stats_dirty_secs = 0;
            fx.push(Effect::SaveStats);
        }
        if let Some(f) = &mut self.e.focus {
            f.work_elapsed += 1;
        }
        // Count this work second, but let a break starting on the same tick take priority.
        let count_reminders = !group || self.e.smart_reason.is_none();
        if count_reminders {
            self.advance_reminders();
        }

        // The next break is either the eye break or (during a focus session) a focus break.
        let (rem, focus_next) = self.next_break();
        let span = if focus_next { self.focus_work_secs() } else { self.interval_secs() };
        let fs_action = self.fullscreen_action();
        if fs_action == Some("show") {
            // Fullscreen app, but the user chose to be interrupted anyway: carry on as if
            // smart pause were off for breaks (wellness reminders are still held).
        } else if matches!(fs_action, Some("notify" | "skip")) {
            if rem <= 0 {
                self.pass_break(fs_action == Some("notify"), &mut fx);
            } else {
                self.hide_prebreak(&mut fx);
            }
            return fx;
        } else if self.e.smart_reason.is_some() && !self.e.hold_overdue {
            // Only a break that is actually due counts as "held".
            let max = self.settings.smart.max_hold_mins as u64 * 60;
            if rem <= 0 {
                self.e.held_secs += 1;
            }
            if max > 0 && self.e.held_secs >= max {
                // Stuck reason: stop honouring it for this break. Rewind so the normal
                // heads-up runs its full lead countdown, then the break starts.
                self.e.hold_overdue = true;
                let lead = self.settings.prebreak_secs as u64;
                if self.settings.prebreak_enabled && lead > 0 && span > lead {
                    match &mut self.e.focus {
                        Some(f) if focus_next => f.work_elapsed = span - lead,
                        _ => self.e.work_secs = span - lead,
                    }
                }
            } else {
                self.hide_prebreak(&mut fx);
                return fx;
            }
        }

        // (the hold above may have rewound the countdown)
        let rem = self.next_break().0;
        let lead = self.settings.prebreak_secs as u64;
        if self.settings.prebreak_enabled
            && !self.e.prebreak_shown
            && lead > 0
            && span > lead
            && rem <= lead as i64
        {
            self.e.prebreak_shown = true;
            fx.push(Effect::ShowPrebreak);
        }

        if rem <= 0 {
            // After a long smart-pause hold the break has waited enough; and in a game the
            // keys never stop, so typing would only hold it up again.
            if self.settings.wait_while_typing
                && !self.e.hold_overdue
                && idle.input.is_some_and(|seconds| seconds < 2)
                && self.e.typing_wait < MAX_TYPING_WAIT
            {
                self.e.typing_wait += 1;
            } else {
                self.start_scheduled_break(&mut fx);
            }
        } else if count_reminders {
            // Keep due reminders pending while waiting for a typing pause.
            // Snoozing releases them. Taking a break follows the reset setting.
            self.show_pending_reminders(&mut fx);
        }
        fx
    }

    pub fn recover_group_break(&mut self, downtime: u64) {
        self.e.smart_live = false;
        self.e.smart_reason = None;
        self.e.smart_hold_until = 0;
        if let Some(b) = &mut self.e.brk {
            if downtime < b.remaining() {
                b.elapsed_secs += downtime;
            } else {
                let mut ignored = Vec::new();
                let stats = std::mem::take(&mut self.stats);
                self.finish_break(false, &mut ignored);
                self.stats = stats;
            }
        }
    }

    fn observe_planned_clock(&mut self, wall: i64, continuous: Option<i64>) {
        let expected = continuous.and_then(|continuous| {
            let (previous_wall, previous_continuous) = self.e.planned_clock_sample.replace((wall, continuous))?;
            let expected = previous_wall.saturating_add(continuous.saturating_sub(previous_continuous));
            // Wall and continuous samples are rounded independently to whole seconds.
            (wall.abs_diff(expected) > 1).then(|| self.schedule_time(expected))
        });
        if expected.is_none() && self.e.planned_clock_skips.is_empty() {
            return;
        }
        let current = self.schedule_time(wall);
        // A clock edit must not open a catch-up window. Preserve an already
        // eligible occurrence and clear skips when their windows are left.
        self.e.planned_clock_skips = self.settings.planned.iter().filter_map(|plan| {
            let key = Self::planned_key(plan, &current)?;
            (self.e.planned_clock_skips.contains(&key)
                || expected.as_ref().is_some_and(|time| Self::planned_key(plan, time).as_ref() != Some(&key)))
                .then_some(key)
        }).collect();
    }

    fn planned_key(
        plan: &crate::settings::PlannedBreak,
        now: &chrono::DateTime<chrono::FixedOffset>,
    ) -> Option<String> {
        let day = now.weekday().num_days_from_monday() as usize;
        if !plan.enabled || !plan.days.get(day).copied().unwrap_or(false) {
            return None;
        }
        let at = parse_hm(&plan.time)?;
        let minute = now.hour() * 60 + now.minute();
        // A meeting may delay an eligible plan by up to 30 minutes.
        (minute >= at && minute < at + 30).then(|| format!("{}@{}", plan.id, now.date_naive()))
    }

    fn due_planned(&mut self, wall: i64) -> Option<crate::settings::PlannedBreak> {
        let now = self.schedule_time(wall);
        self.settings.planned.iter().find_map(|plan| {
            let key = Self::planned_key(plan, &now)?;
            (!self.e.planned_clock_skips.contains(&key) && self.e.planned_fired.insert(key))
                .then(|| plan.clone())
        })
    }

    fn reset_reminder_timers(&mut self) {
        self.e.reminder_elapsed.clear();
        // Held reminders belong to the previous stretch of work.
        self.e.pending_reminders.clear();
    }

    fn reset_reminders_after_break(&mut self) {
        if self.settings.wellness.reset_after_break {
            self.reset_reminder_timers();
        }
    }

    fn advance_reminders(&mut self) {
        for r in self.settings.all_reminders().into_iter().filter(|r| r.enabled && r.interval_mins > 0) {
            let elapsed = self.e.reminder_elapsed.entry(r.id.clone()).or_default();
            *elapsed += 1;
            if *elapsed >= r.interval_mins as u64 * 60 {
                *elapsed = 0;
                if !self.e.pending_reminders.iter().any(|p| p.id == r.id) {
                    self.e.pending_reminders.push(r.clone());
                }
            }
        }
    }

    fn show_pending_reminders(&mut self, fx: &mut Vec<Effect>) {
        // Smart pause (a call, a fullscreen game, Do Not Disturb…) holds wellness
        // reminders too; they stay pending (at most one per kind) and show once it ends.
        let held = self.e.smart_reason.is_some() && !self.e.hold_overdue;
        if !held && !self.e.pending_reminders.is_empty() {
            // A hold can outlive a settings edit. Keep delivery order, but use the
            // current content and options and drop deleted or disabled reminders.
            let configured = self.settings.all_reminders();
            let mut list: Vec<_> = self.e.pending_reminders.drain(..)
                .filter_map(|pending| configured.iter().copied()
                    .find(|r| r.id == pending.id && r.enabled && r.interval_mins > 0)
                    .cloned())
                .collect();
            if list.is_empty() {
                return;
            }
            // A combined bubble plays every new item in delivery order. Separate
            // popups keep all sticky items and the longest-waiting transient one.
            if !self.settings.wellness.combine {
                let shown_at = |r: &Reminder| self.e.reminder_shown_at.get(&r.id).copied().unwrap_or(0);
                if let Some(keep) = list.iter().filter(|r| !r.sticky).min_by_key(|r| shown_at(r)).map(|r| r.id.clone()) {
                    list.retain(|r| r.sticky || r.id == keep);
                }
            }
            for r in &list {
                self.e.reminder_seq += 1;
                self.e.reminder_shown_at.insert(r.id.clone(), self.e.reminder_seq);
            }
            self.day_at(now_epoch()).reminders_shown += list.len() as u32;
            if self.settings.wellness.combine {
                fx.push(Effect::ShowReminders(list));
            } else {
                for r in list {
                    fx.push(Effect::ShowReminders(vec![r]));
                }
            }
        }
    }

    /// The non-default fullscreen choice, when it applies right now.
    fn fullscreen_action(&self) -> Option<&str> {
        if !(self.e.smart_reason.is_some() && self.e.smart_fullscreen) {
            return None;
        }
        match self.settings.smart.fullscreen_action.as_str() {
            a @ ("notify" | "skip" | "show") => Some(a),
            _ => None,
        }
    }

    /// Skip a scheduled break before it starts, manually or via fullscreen policy.
    /// Advance the selected cycle once. Only fullscreen "notify" sends a notice.
    fn pass_break(&mut self, notify: bool, fx: &mut Vec<Effect>) {
        let (_, focus_next) = self.next_break();
        let long = self.next_break_is_long(focus_next);
        let kind = if focus_next { "focus" } else if long { "long" } else { "short" };
        let secs = self.scheduled_break_duration(focus_next, long);
        match kind {
            "long" => self.e.short_count = 0,
            "short" => self.e.short_count += 1,
            _ => self.advance_focus(),
        }
        self.advance_tray_cycle();
        self.reset_work_countdown();
        self.hide_prebreak(fx);
        self.reset_hold();
        self.day_at(now_epoch()).breaks_skipped += 1;
        fx.push(Effect::SaveStats);
        if notify {
            fx.push(Effect::NotifyDue { kind: kind.into(), secs });
        }
    }

    // Both waits belong to the current due break, including while paused.
    fn reset_hold(&mut self) {
        self.e.typing_wait = 0;
        self.e.held_secs = 0;
        self.e.hold_overdue = false;
    }

    fn hide_prebreak(&mut self, fx: &mut Vec<Effect>) {
        if self.e.prebreak_shown {
            self.e.prebreak_shown = false;
            fx.push(Effect::HidePrebreak);
        }
    }

    fn next_message(&mut self) -> String {
        let msgs: Vec<&String> = self
            .settings
            .messages
            .iter()
            .filter(|m| !m.trim().is_empty())
            .collect();
        if msgs.is_empty() {
            return "Rest your eyes for a moment.".into();
        }
        self.e.msg_index = (self.e.msg_index + 1) % msgs.len();
        msgs[self.e.msg_index].clone()
    }

    fn start_focus_break(&mut self, fx: &mut Vec<Effect>) {
        let long = self.next_break_is_long(true);
        let title = if long { "Long focus break" } else { "Focus break" };
        let secs = self.scheduled_break_duration(true, long);
        self.start_break_with("focus", title.into(), "timer".into(), secs, fx);
    }

    /// Moves the session on after a focus break (or a skipped one); ends it after the last.
    fn advance_focus(&mut self) {
        let total = self.focus_total();
        if let Some(f) = &mut self.e.focus {
            if f.cycle >= total {
                self.e.focus = None;
            } else {
                f.cycle += 1;
                f.work_elapsed = 0;
                f.extend_secs = 0;
                f.countdown_total_secs = 0;
                f.offline_extension = OfflineExtension::default();
            }
        }
    }

    fn start_scheduled_break(&mut self, fx: &mut Vec<Effect>) {
        if self.next_break().1 {
            return self.start_focus_break(fx);
        }
        let long = self.next_is_long();
        let (kind, title) = if long {
            ("long", "Long break")
        } else {
            ("short", "Time for a break")
        };
        let secs = self.scheduled_break_duration(false, long);
        self.start_break_with(kind, title.into(), String::new(), secs, fx);
    }

    fn start_break_with(&mut self, kind: &str, title: String, icon: String, secs: u64, fx: &mut Vec<Effect>) {
        if self.e.brk.is_some() {
            return;
        }
        if self.e.prebreak_shown {
            self.e.prebreak_shown = false;
            fx.push(Effect::HidePrebreak);
        }
        self.advance_tray_cycle();
        let message = self.next_message();
        self.e.brk = Some(BreakInfo {
            kind: kind.into(),
            title,
            icon,
            message,
            total_secs: secs,
            elapsed_secs: 0,
        });
        self.e.break_started_at = Some(now_epoch());
        if self.group_zone.is_some() {
            self.e.group_break_presented = false;
        }
        self.reset_hold();
        fx.push(Effect::StartBreak);
        if self.settings.haptics {
            fx.push(Effect::Haptic(Haptic::Start));
        }
        if self.settings.lock_on_break {
            fx.push(Effect::Lock);
        }
        fx.push(Effect::Hook {
            cmd: self.settings.hooks.on_break_start.clone(),
            event: "break-start",
            kind: kind.into(),
            secs,
        });
    }

    fn finish_break(&mut self, taken: bool, fx: &mut Vec<Effect>) {
        let Some(b) = self.e.brk.take() else { return };
        self.advance_tray_cycle();
        let interrupted = taken && self.group_zone.is_some() && !self.e.group_break_presented;
        let taken = taken && !interrupted;
        let date = self.e.break_started_at.take().unwrap_or_else(now_epoch);
        match b.kind.as_str() {
            "long" => self.e.short_count = 0,
            "short" => self.e.short_count += 1,
            "focus" => self.advance_focus(),
            _ => {}
        }
        // A deliberate break doesn't reset the countdown when skipped.
        let resume_countdown = !taken && b.kind == "custom";
        if !resume_countdown {
            self.reset_work_countdown();
        }
        self.e.prebreak_shown = false;
        self.reset_hold();
        if taken {
            self.reset_reminders_after_break();
        }
        if self.inherited_break_deadline.take().is_some() {
            fx.push(Effect::EndBreak { delay_ms: 0 });
            return;
        }
        {
            let day = self.day_at(date);
            if taken {
                day.breaks_taken += 1;
            } else if !interrupted {
                day.breaks_skipped += 1;
            }
        }
        fx.push(Effect::EndBreak { delay_ms: if taken { 1500 } else { 950 } });
        if self.settings.haptics {
            fx.push(Effect::Haptic(Haptic::End));
        }
        fx.push(Effect::SaveStats);
        fx.push(Effect::Hook {
            cmd: self.settings.hooks.on_break_end.clone(),
            event: if interrupted { "break-interrupted" } else if taken { "break-end" } else { "break-skip" },
            kind: b.kind,
            secs: b.elapsed_secs,
        });
    }

    // ------------------------------------------------------------- actions

    pub fn take_break_now(&mut self, mins: Option<u32>) -> Vec<Effect> {
        let mut fx = Vec::new();
        let secs = match mins {
            Some(m) if m > 0 => m as u64 * 60,
            _ => self.settings.break_secs.max(5) as u64,
        };
        self.start_break_with("custom", "Break time".into(), String::new(), secs, &mut fx);
        fx
    }

    /// Skip or end the current break, honoring the difficulty rules.
    pub fn skip_or_end_break(&mut self) -> Vec<Effect> {
        self.skip_inner(false)
    }

    /// The Skip button of the break screen was held long enough (Firm mode).
    pub fn skip_held(&mut self) -> Vec<Effect> {
        self.skip_inner(true)
    }

    fn skip_inner(&mut self, held: bool) -> Vec<Effect> {
        let mut fx = Vec::new();
        let (mut can_skip, _, can_end) = self.skip_rules();
        // Firm: a plain skip (Esc, tray, shortcut) is refused while the break screen is up,
        // since that one has the hold-to-skip button. Styles without clickable buttons
        // (gentle, notification) have nothing to hold, so the tray / shortcut still skip.
        if self.settings.skip_difficulty == "firm" && !held && !matches!(self.settings.break_style.as_str(), "gentle" | "notify") {
            can_skip = false;
        }
        if can_end {
            let deliberate = matches!(self.e.brk.as_ref().map(|b| b.kind.as_str()), Some("planned" | "custom"));
            // A deliberate break counts as taken (and resets the countdown) once it lasted
            // at least a normal break, or most of its own length.
            let normal = self.settings.break_secs.max(5) as u64;
            let taken = !deliberate
                || self.e.brk.as_ref().map(|b| {
                    b.elapsed_secs >= normal || b.elapsed_secs as f64 >= b.total_secs as f64 * END_EARLY_FRACTION
                }).unwrap_or(false);
            self.finish_break(taken, &mut fx);
        } else if can_skip {
            self.finish_break(false, &mut fx);
        }
        fx
    }

    /// Skip the upcoming break (from the heads-up or the tray).
    pub fn skip_next(&mut self) -> Vec<Effect> {
        let mut fx = Vec::new();
        if self.e.brk.is_some() {
            return self.skip_or_end_break();
        }
        if self.settings.skip_difficulty == "hardcore" {
            return fx;
        }
        self.pass_break(false, &mut fx);
        // An explicit skip starts a fresh cycle even if reminders count through breaks.
        self.reset_reminder_timers();
        fx
    }

    pub fn snooze(&mut self, mins: u32) -> Vec<Effect> {
        let mut fx = Vec::new();
        if self.settings.skip_difficulty == "hardcore" {
            return fx;
        }
        // Snooze from now in active time, without rewriting work already done.
        let delay = mins as u64 * 60;
        if self.next_break().1 {
            self.extend_merged_focus_to(delay as i64);
        } else {
            let base = self.e.group_work_mins.unwrap_or(self.settings.work_mins).max(1) as u64 * 60;
            self.e.snooze_secs = (self.e.work_secs + delay).saturating_sub(base);
            self.e.extend_secs = 0;
            self.e.countdown_total_secs = 0;
            self.e.offline_extension = OfflineExtension::default();
            // A focus break inside the snooze can merge at the new deadline.
            self.extend_focus_to(delay as i64);
        }
        self.advance_tray_cycle();
        self.reset_hold();
        self.hide_prebreak(&mut fx);
        // Suppress an immediate repeat, but don't consume a future warning
        // when a preview was snoozed well before the scheduled heads-up.
        if self.next_break().0 <= i64::from(self.settings.prebreak_secs) + 5 {
            self.e.prebreak_shown = true;
        }
        fx
    }

    pub fn start_now(&mut self) -> Vec<Effect> {
        let mut fx = Vec::new();
        self.start_scheduled_break(&mut fx);
        fx
    }

    pub fn pause(&mut self, mins: Option<i64>) -> Vec<Effect> {
        let mut fx = Vec::new();
        let duration = mins.map(|m| m.saturating_mul(60).max(0));
        self.e.pause = Some(duration.map(|secs| self.clock_now().saturating_add(secs)));
        self.e.pause_total_secs = duration.map(|secs| secs as u64);
        self.advance_tray_cycle();
        self.hide_prebreak(&mut fx);
        fx
    }

    pub fn pause_until_tomorrow(&mut self) -> Vec<Effect> {
        self.pause_until_tomorrow_at(now_epoch())
    }

    fn pause_until_tomorrow_at(&mut self, wall: i64) -> Vec<Effect> {
        let mut fx = Vec::new();
        if let Some(t) = self.next_schedule_midnight(wall) {
            let duration = t.saturating_sub(wall).max(0);
            self.e.pause = Some(Some(self.clock_now().saturating_add(duration)));
            self.e.pause_total_secs = Some(duration as u64);
        } else {
            self.e.pause = Some(None);
            self.e.pause_total_secs = None;
        }
        self.advance_tray_cycle();
        self.hide_prebreak(&mut fx);
        fx
    }

    fn next_schedule_midnight(&self, wall: i64) -> Option<i64> {
        let midnight = self.schedule_time(wall).date_naive().succ_opt()?.and_hms_opt(0, 0, 0)?;
        if self.group_zone.is_none() && self.offline_schedule_zone.is_none() {
            return midnight.and_local_timezone(Local).single().map(|t| t.timestamp());
        }
        // Offsets before and after the date can differ at a transition. Accept a
        // candidate only if converting through the named zone gives the same midnight.
        let utc_midnight = midnight.and_utc().timestamp();
        let mut candidates = [-86_400, 86_400].into_iter()
            .map(|delta| *self.schedule_time(utc_midnight + delta).offset())
            .filter_map(|offset| midnight.and_local_timezone(offset).single())
            .map(|candidate| candidate.timestamp())
            .filter(|&candidate| self.schedule_time(candidate).naive_local() == midnight);
        let selected = candidates.next()?;
        candidates.all(|other| other == selected).then_some(selected)
    }

    pub fn resume(&mut self) {
        if self.e.pause.take().is_some() {
            self.advance_tray_cycle();
        }
        self.e.pause_total_secs = None;
    }

    pub fn restore_group_pause(&mut self, remaining: u64, downtime: u64) -> Option<u64> {
        let left = remaining.saturating_sub(downtime).min(i64::MAX as u64);
        if left == 0 {
            self.resume();
            return None;
        }
        self.e.pause = Some(Some(self.clock_now().saturating_add(left as i64)));
        Some(left)
    }

    /// Starts a focus session (cycle 1). The eye-break countdown keeps running and is
    /// merged with the focus breaks, see `next_break`.
    pub fn start_focus(&mut self) {
        self.start_focus_for(None);
    }

    /// Like `start_focus`, with a work period of `mins` instead of the setting.
    pub fn start_focus_for(&mut self, mins: Option<u32>) {
        let replacing_focus = self.next_break().1;
        self.advance_tray_cycle();
        self.e.focus = Some(FocusSession {
            cycle: 1,
            work_mins: mins.filter(|m| *m > 0),
            ..FocusSession::default()
        });
        if replacing_focus || self.next_break().1 {
            self.reset_hold();
        }
    }

    /// Stops the session; the normal eye-break schedule carries on untouched.
    pub fn stop_focus(&mut self) -> Vec<Effect> {
        let mut fx = Vec::new();
        if self.next_break().1 {
            self.reset_hold();
        }
        if self.e.focus.take().is_some() {
            self.advance_tray_cycle();
        }
        // A heads-up for a focus break that no longer exists.
        self.hide_prebreak(&mut fx);
        fx
    }

    pub fn toggle_focus(&mut self) -> Vec<Effect> {
        if self.e.focus.is_some() {
            self.stop_focus()
        } else {
            self.start_focus();
            Vec::new()
        }
    }

    pub fn reminder_done(&mut self) {
        self.day_at(now_epoch()).reminders_done += 1;
    }
}


fn signed_remaining(total: u64, elapsed: u64) -> i64 {
    (total as i128 - elapsed as i128).clamp(i64::MIN as i128, i64::MAX as i128) as i64
}

pub fn now_epoch() -> i64 {
    chrono::Utc::now().timestamp()
}

fn remaining_secs(duration: Duration) -> u64 {
    duration.as_secs().saturating_add(u64::from(duration.subsec_nanos() != 0))
}

/// A wait in words: "45 seconds", "1 minute", "12 minutes" (rounded up).
fn fmt_wait(secs: u64, tr: &dyn Fn(&str, &[(&str, &str)]) -> String) -> String {
    if secs < 60 {
        tr("{n} seconds", &[("n", &secs.to_string())])
    } else {
        let m = secs.div_ceil(60);
        if m == 1 {
            tr("1 minute", &[])
        } else {
            tr("{n} minutes", &[("n", &m.to_string())])
        }
    }
}

pub fn fmt_dur(secs: u64) -> String {
    if secs >= 3600 {
        format!("{}h {:02}m", secs / 3600, (secs % 3600) / 60)
    } else if secs >= 60 {
        format!("{}:{:02}", secs / 60, secs % 60)
    } else {
        format!("{}s", secs)
    }
}

#[cfg(test)]
#[path = "engine_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "engine_focus_tests.rs"]
mod focus_tests;
