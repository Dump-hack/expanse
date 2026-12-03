use chrono::{DateTime, FixedOffset, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct DayStats {
    pub screen_secs: u64,
    pub rest_secs: u64,
    pub incomplete_secs: u64,
    pub breaks_taken: u32,
    pub breaks_skipped: u32,
    pub natural_breaks: u32,
    pub reminders_shown: u32,
    pub reminders_done: u32,
    pub longest_stretch_secs: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Stats {
    pub days: BTreeMap<String, DayStats>,
}

pub fn today_key() -> String {
    chrono::Local::now().format("%Y-%m-%d").to_string()
}

#[cfg(target_os = "macos")]
pub fn group_time_zone() -> String {
    core_foundation::timezone::CFTimeZone::system()
        .name()
        .to_string()
}

#[cfg(not(target_os = "macos"))]
pub fn group_time_zone() -> String {
    "UTC".into()
}

/// Resolve the saved group zone at the event's instant, including past DST transitions.
pub fn group_time_at(zone: &str, utc_seconds: i64) -> DateTime<FixedOffset> {
    let utc = DateTime::<Utc>::from_timestamp(utc_seconds, 0).unwrap_or(DateTime::UNIX_EPOCH);
    #[cfg(target_os = "macos")]
    {
        use core_foundation::base::{kCFAllocatorDefault, TCFType};
        use core_foundation::date::kCFAbsoluteTimeIntervalSince1970;
        use core_foundation::string::CFString;
        use core_foundation::timezone::{
            CFTimeZone, CFTimeZoneCreateWithName, CFTimeZoneGetSecondsFromGMT,
        };

        let name = CFString::new(zone);
        // Core Foundation uses 2001-01-01 UTC for its epoch. A Create result belongs to us.
        unsafe {
            let raw = CFTimeZoneCreateWithName(kCFAllocatorDefault, name.as_concrete_TypeRef(), 0);
            if !raw.is_null() {
                let tz = CFTimeZone::wrap_under_create_rule(raw);
                let instant = utc.timestamp() as f64 - kCFAbsoluteTimeIntervalSince1970;
                let seconds = CFTimeZoneGetSecondsFromGMT(tz.as_concrete_TypeRef(), instant);
                if let Some(offset) = FixedOffset::east_opt(seconds as i32) {
                    return utc.with_timezone(&offset);
                }
            }
        }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = zone;
    utc.fixed_offset()
}

impl Stats {
    pub fn load(path: &PathBuf) -> Self {
        match std::fs::read_to_string(path) {
            Ok(text) => serde_json::from_str(&text).unwrap_or_else(|_error| {
                crate::log_warn!("stats.json is not valid ({_error}); starting with empty stats");
                Stats::default()
            }),
            Err(_) => Stats::default(),
        }
    }

    pub fn save(&self, path: &PathBuf) {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(s) = serde_json::to_string(self) {
            let tmp = path.with_extension("tmp");
            if std::fs::write(&tmp, s).is_ok() {
                let _ = std::fs::rename(&tmp, path);
            }
        }
    }

    pub fn today(&mut self) -> &mut DayStats {
        self.on_date(today_key())
    }

    pub fn on_date(&mut self, key: String) -> &mut DayStats {
        // keep about a year of history
        if self.days.len() > 400 {
            if let Some(first) = self.days.keys().next().cloned() {
                self.days.remove(&first);
            }
        }
        self.days.entry(key).or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn group_days_follow_midnight_and_daylight_saving_in_the_saved_zone() {
        let local_time = |zone, instant| {
            let epoch = DateTime::parse_from_rfc3339(instant).unwrap().timestamp();
            group_time_at(zone, epoch).format("%F %T %:z").to_string()
        };
        let shanghai = "Asia/Shanghai";
        assert_eq!(
            local_time(shanghai, "2026-12-02T15:59:59Z"),
            "2026-12-02 23:59:59 +08:00"
        );
        assert_eq!(
            local_time(shanghai, "2026-12-02T16:00:00Z"),
            "2026-12-03 00:00:00 +08:00"
        );
        let new_york = "America/New_York";
        assert_eq!(
            local_time(new_york, "2026-03-08T06:59:59Z"),
            "2026-03-08 01:59:59 -05:00"
        );
        assert_eq!(
            local_time(new_york, "2026-03-08T07:00:00Z"),
            "2026-03-08 03:00:00 -04:00"
        );
        assert_eq!(
            local_time(new_york, "2026-11-01T05:30:00Z"),
            "2026-11-01 01:30:00 -04:00"
        );
        assert_eq!(
            local_time(new_york, "2026-11-01T06:30:00Z"),
            "2026-11-01 01:30:00 -05:00"
        );
        assert!(!group_time_zone().is_empty());
    }

    #[test]
    fn new_metrics_default_to_zero_in_existing_history() {
        let mut stats: Stats =
            serde_json::from_str(r#"{"days":{"2026-12-02":{"screen_secs":42}}}"#).unwrap();
        let day = stats.on_date("2026-12-02".into());
        assert_eq!(
            (day.screen_secs, day.rest_secs, day.incomplete_secs),
            (42, 0, 0)
        );
        assert_eq!(
            group_time_at("invalid/group-zone", 0)
                .offset()
                .local_minus_utc(),
            0
        );
    }
}
