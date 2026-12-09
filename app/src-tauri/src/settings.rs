use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Reminder {
    pub id: String,
    pub enabled: bool,
    pub title: String,
    pub body: String,
    pub icon: String,
    pub interval_mins: u32,
    /// small | medium | large
    pub size: String,
    /// sound id or "none"
    pub sound: String,
    /// stay on screen until ticked off
    pub sticky: bool,
}

impl Default for Reminder {
    fn default() -> Self {
        Self {
            id: "custom".into(),
            enabled: true,
            title: "Reminder".into(),
            body: String::new(),
            icon: "water_drop".into(),
            interval_mins: 45,
            size: "medium".into(),
            sound: "drop".into(),
            sticky: false,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Wellness {
    pub posture: Reminder,
    pub blink: Reminder,
    pub custom: Vec<Reminder>,
    pub combine: bool,
    pub reset_after_break: bool,
    pub ripple: bool,
}

impl Default for Wellness {
    fn default() -> Self {
        Self {
            posture: Reminder {
                id: "posture".into(),
                enabled: true,
                title: "Sit tall".into(),
                body: "Shoulders back, feet flat, screen at eye level.".into(),
                icon: "accessibility_new".into(),
                interval_mins: 30,
                size: "medium".into(),
                sound: "soft".into(),
                sticky: false,
            },
            blink: Reminder {
                id: "blink".into(),
                enabled: true,
                title: "Blink slowly".into(),
                body: "Close your eyes for a moment and blink a few times.".into(),
                icon: "visibility".into(),
                interval_mins: 15,
                size: "small".into(),
                sound: "none".into(),
                sticky: false,
            },
            custom: vec![],
            combine: true,
            reset_after_break: false,
            ripple: true,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct SmartPause {
    pub enabled: bool,
    pub meetings: bool,
    pub fullscreen: bool,
    /// What happens when a break comes due while a fullscreen app is in front:
    /// wait (hold it until the app ends) | notify (a quiet notification, no break
    /// window) | show (the break goes ahead anyway) | skip (drop this break).
    pub fullscreen_action: String,
    /// Hold breaks while the system's Do Not Disturb / Focus mode is on.
    pub dnd: bool,
    /// Hold breaks while sharing or recording the screen.
    pub screen_share: bool,
    pub apps: Vec<String>,
    pub cooldown_secs: u32,
    /// Longest a due break may be held by smart pause, in minutes. 0 = no limit.
    pub max_hold_mins: u32,
}

impl Default for SmartPause {
    fn default() -> Self {
        Self {
            enabled: true,
            meetings: true,
            fullscreen: true,
            fullscreen_action: "wait".into(),
            dnd: true,
            screen_share: true,
            apps: vec![],
            cooldown_secs: 60,
            max_hold_mins: 60,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct OfficeHours {
    pub enabled: bool,
    /// Monday..Sunday
    pub days: Vec<bool>,
    pub start: String,
    pub end: String,
}

impl Default for OfficeHours {
    fn default() -> Self {
        Self {
            enabled: false,
            days: vec![true, true, true, true, true, false, false],
            start: "09:00".into(),
            end: "18:00".into(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct PlannedBreak {
    pub id: String,
    pub enabled: bool,
    pub title: String,
    pub icon: String,
    pub time: String,
    pub duration_mins: u32,
    pub days: Vec<bool>,
}

impl Default for PlannedBreak {
    fn default() -> Self {
        Self {
            id: "lunch".into(),
            enabled: true,
            title: "Lunch".into(),
            icon: "restaurant".into(),
            time: "12:30".into(),
            duration_mins: 30,
            days: vec![true, true, true, true, true, false, false],
        }
    }
}

/// Pomodoro-style focus session that runs alongside the eye breaks.
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Focus {
    /// Minutes of screen time between focus breaks.
    pub work_mins: u32,
    pub break_mins: u32,
    pub long_break_mins: u32,
    /// A session is this many focus periods; the last one ends in the long break.
    pub long_every: u32,
    /// An eye break due within this many minutes of a focus break is folded into it.
    pub merge_window_mins: u32,
}

impl Default for Focus {
    fn default() -> Self {
        Self { work_mins: 25, break_mins: 5, long_break_mins: 15, long_every: 4, merge_window_mins: 3 }
    }
}

/// Global hotkeys. All empty by default: a global hotkey takes its keys from
/// every other app, so the person picks their own in Keyboard Shortcuts.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Shortcuts {
    pub take_break: String,
    pub toggle_pause: String,
    pub skip_break: String,
    /// Starts or stops a focus session.
    pub toggle_focus: String,
}

/// Optional evening screen filter: warms and dims the display on a schedule.
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Evening {
    /// Run the schedule. Off by default; the tray toggle works either way.
    pub enabled: bool,
    /// Start of the evening, "HH:MM".
    pub from: String,
    /// End of the evening (may be after midnight), "HH:MM".
    pub to: String,
    /// Minutes the filter takes to fade in after `from` and out after `to`.
    pub transition_mins: u32,
    /// Colour temperature at full strength, in kelvin (1900..=6500; 6500 = no tint).
    pub temperature: u32,
    /// Extra dimming at full strength, in percent (0..=60).
    pub dim: u32,
}

impl Default for Evening {
    fn default() -> Self {
        Self { enabled: false, from: "21:00".into(), to: "07:00".into(), transition_mins: 30, temperature: 3400, dim: 10 }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Hooks {
    pub on_break_start: String,
    pub on_break_end: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Settings {
    /// balanced | deep_focus | eye_care | wellness | custom
    pub mode: String,
    pub work_mins: u32,
    pub break_secs: u32,
    pub long_enabled: bool,
    pub long_mins: u32,
    pub long_every: u32,

    /// casual | balanced | hardcore
    pub skip_difficulty: String,
    pub wait_while_typing: bool,
    pub allow_end_early: bool,
    pub lock_on_break: bool,
    pub pause_media: bool,
    /// Local opt-in for the macOS playback evidence detector.
    #[cfg(target_os = "macos")]
    pub video_playback_presence: bool,
    /// Guided eye and stretch exercises on the break screen (long, planned, focus and custom breaks).
    pub exercises: bool,
    /// Also offer a short eye routine during the short breaks.
    pub exercises_short: bool,

    pub prebreak_enabled: bool,
    pub prebreak_secs: u32,
    pub prebreak_visible_secs: u32,
    /// cursor (a small countdown next to the mouse) | card (heads-up card with snooze buttons)
    pub prebreak_style: String,

    pub messages: Vec<String>,
    /// fullscreen | split | gentle | notify
    pub break_style: String,
    /// aurora | nebula | ripple | gradient | image
    pub background: String,
    pub gradient: String,
    pub has_image: bool,
    /// File name of the user's break screen stylesheet (stored as `break-theme.css`
    /// in the app data folder); empty when there is none.
    pub break_css: String,
    pub texture: String,
    pub sound_enabled: bool,
    pub sound: String,
    pub volume: f32,
    /// Force Touch trackpad taps during breaks (macOS only; ignored elsewhere).
    pub haptics: bool,

    pub idle_reset_mins: u32,
    pub smart: SmartPause,
    pub office_hours: OfficeHours,
    pub planned: Vec<PlannedBreak>,
    pub wellness: Wellness,
    pub focus: Focus,
    pub shortcuts: Shortcuts,
    /// Set once the old default shortcuts (Ctrl/Cmd+Alt+B/P/S) were cleared. Older
    /// settings files lack it (field-level default: false) and get migrated.
    #[serde(default)]
    pub shortcuts_opt_in: bool,
    pub hooks: Hooks,
    pub evening: Evening,
    pub launch_at_login: bool,
    /// system | light | dark
    pub theme: String,
    pub onboarded: bool,
    /// Legacy backup field. This fork has no built-in updater.
    pub check_updates: bool,
    /// Write debug-level detail to the log file (also `--verbose`).
    pub verbose_logging: bool,
    /// Show the time until the next break beside the tray icon (macOS menu bar, some Linux panels).
    pub tray_countdown: bool,
    /// Draw the time until the next break into the tray icon (Windows, where text can't sit beside it).
    pub tray_icon_countdown: bool,
    /// A release the user chose to skip (e.g. "1.1.0").
    pub skipped_update: String,
    /// "system" or a language code: en, pt, es, fr, de
    pub language: String,
    /// Audio files the user added; referenced from sound pickers as "file:<id>".
    pub custom_sounds: Vec<CustomSound>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct CustomSound {
    pub id: String,
    pub name: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            mode: "balanced".into(),
            work_mins: 20,
            break_secs: 20,
            long_enabled: false,
            long_mins: 5,
            long_every: 3,
            skip_difficulty: "balanced".into(),
            wait_while_typing: true,
            allow_end_early: true,
            lock_on_break: false,
            pause_media: false,
            #[cfg(target_os = "macos")]
            video_playback_presence: false,
            exercises: false,
            exercises_short: false,
            prebreak_enabled: true,
            prebreak_secs: 60,
            prebreak_visible_secs: 10,
            prebreak_style: "cursor".into(),
            messages: vec![
                "Look at something at least 20 feet away.".into(),
                "Let your eyes go soft. Breathe out slowly.".into(),
                "Roll your shoulders back a few times.".into(),
                "Stand up and stretch — your back will thank you.".into(),
                "Sip some water.".into(),
            ],
            break_style: "fullscreen".into(),
            background: "blur".into(),
            gradient: "dusk".into(),
            has_image: false,
            break_css: String::new(),
            texture: "linen".into(),
            sound_enabled: true,
            sound: "chime".into(),
            volume: 0.6,
            haptics: false,
            idle_reset_mins: 5,
            smart: SmartPause::default(),
            office_hours: OfficeHours::default(),
            planned: vec![],
            wellness: Wellness::default(),
            focus: Focus::default(),
            shortcuts: Shortcuts::default(),
            shortcuts_opt_in: true,
            hooks: Hooks::default(),
            evening: Evening::default(),
            launch_at_login: true,
            theme: "system".into(),
            onboarded: false,
            check_updates: false,
            verbose_logging: false,
            tray_countdown: true,
            tray_icon_countdown: false,
            skipped_update: String::new(),
            custom_sounds: Vec::new(),
            language: "system".into(),
        }
    }
}

impl Settings {
    pub fn load(path: &PathBuf) -> Self {
        let mut s: Settings = match std::fs::read_to_string(path) {
            Ok(text) => serde_json::from_str(&text).unwrap_or_else(|_error| {
                crate::log_warn!("settings.json is not valid ({_error}); using defaults");
                Settings::default()
            }),
            Err(_error) => {
                #[cfg(debug_assertions)]
                if _error.kind() != std::io::ErrorKind::NotFound {
                    crate::log_warn!("couldn't read settings.json ({_error}); using defaults");
                }
                Settings::default()
            }
        };
        s.migrate();
        s
    }

    /// Older builds stored emoji as icons; icons are now Material Symbol names.
    pub fn migrate(&mut self) {
        let fix = |icon: &mut String, fallback: &str| {
            if icon.is_empty() || !icon.chars().all(|c| c.is_ascii_lowercase() || c == '_') {
                *icon = fallback.to_string();
            }
        };
        fix(&mut self.wellness.posture.icon, "accessibility_new");
        fix(&mut self.wellness.blink.icon, "visibility");
        for r in &mut self.wellness.custom {
            fix(&mut r.icon, "notifications");
        }
        for p in &mut self.planned {
            fix(&mut p.icon, "restaurant");
        }
        let e = &mut self.evening;
        e.temperature = e.temperature.clamp(1900, 6500);
        e.dim = e.dim.min(60);
        e.transition_mins = e.transition_mins.min(120);
        let d = Evening::default();
        if crate::evening::parse_hhmm(&e.from).is_none() {
            e.from = d.from;
        }
        if crate::evening::parse_hhmm(&e.to).is_none() {
            e.to = d.to;
        }
        // Shortcuts used to default to Ctrl/Cmd+Alt+B/P/S, global hotkeys that took
        // those keys from every other app. Clear the ones still on the old default
        // once; shortcuts the person picked themselves stay.
        if !self.shortcuts_opt_in {
            let sc = &mut self.shortcuts;
            for (field, old) in [
                (&mut sc.take_break, "CmdOrCtrl+Alt+B"),
                (&mut sc.toggle_pause, "CmdOrCtrl+Alt+P"),
                (&mut sc.skip_break, "CmdOrCtrl+Alt+S"),
            ] {
                if *field == old {
                    field.clear();
                }
            }
            self.shortcuts_opt_in = true;
        }
    }

    pub fn all_reminders(&self) -> Vec<&Reminder> {
        let mut v = vec![&self.wellness.posture, &self.wellness.blink];
        v.extend(self.wellness.custom.iter().take(5));
        v
    }
}

// ------------------------------------------------------- break screen theme

/// Largest stylesheet accepted for the break screen.
pub const CSS_MAX_BYTES: usize = 256 * 1024;

/// Checks a user stylesheet and returns it cleaned up (no BOM). Errors are English
/// keys translated by the UI.
pub fn validate_css(text: &str) -> Result<String, String> {
    if text.len() > CSS_MAX_BYTES {
        return Err("That stylesheet is too large (max 256 KB).".into());
    }
    let css = text.strip_prefix('\u{feff}').unwrap_or(text);
    if css.trim().is_empty() {
        return Err("That stylesheet is empty.".into());
    }
    // an HTML page or a binary file picked by mistake
    let start = css.trim_start();
    if css.contains('\0') || (start.starts_with('<') && !start.starts_with("<!--")) {
        return Err("That doesn't look like a CSS file.".into());
    }
    if css_loads_other_files(css) {
        return Err("Themes can't load other files. Use data: URLs for images and fonts.".into());
    }
    Ok(css.to_string())
}

/// True when a stylesheet would fetch something: an `@import`, a `url(...)` that
/// isn't a `data:` URL, or a quoted remote address (as in `image-set("https://…")`).
/// The break window then never contacts a server, even with a theme from a shared
/// backup. Comments are skipped and CSS escapes decoded first, so `u\72l(` and
/// `@\69mport` are caught too. Errs on the side of rejecting.
fn css_loads_other_files(css: &str) -> bool {
    let chars: Vec<char> = css.chars().collect();
    let mut i = 0;
    // Decodes one escape starting after the backslash at `chars[i]`; returns the char.
    let escape = |i: &mut usize| -> Option<char> {
        let start = *i;
        let mut hex = String::new();
        while *i < chars.len() && hex.len() < 6 && chars[*i].is_ascii_hexdigit() {
            hex.push(chars[*i]);
            *i += 1;
        }
        if !hex.is_empty() {
            if *i < chars.len() && chars[*i].is_whitespace() {
                *i += 1;
            }
            return Some(u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32).unwrap_or('\u{fffd}'));
        }
        if start < chars.len() {
            *i += 1;
            if chars[start] == '\n' {
                return None; // line continuation inside a string
            }
            return Some(chars[start]);
        }
        None
    };
    let mut out = String::new(); // comments removed, escapes decoded, strings with quotes dropped
    let mut strings = Vec::new();
    while i < chars.len() {
        let c = chars[i];
        if c == '/' && chars.get(i + 1) == Some(&'*') {
            i += 2;
            while i < chars.len() && !(chars[i] == '*' && chars.get(i + 1) == Some(&'/')) {
                i += 1;
            }
            i += 2;
        } else if c == '"' || c == '\'' {
            i += 1;
            let mut s = String::new();
            while i < chars.len() && chars[i] != c && chars[i] != '\n' {
                if chars[i] == '\\' {
                    i += 1;
                    if let Some(d) = escape(&mut i) {
                        s.push(d);
                    }
                } else {
                    s.push(chars[i]);
                    i += 1;
                }
            }
            i += 1;
            out.push('"');
            out.extend(s.chars().filter(|&d| d != '"' && d != '\''));
            out.push('"');
            strings.push(s.trim().to_lowercase());
        } else if c == '\\' {
            i += 1;
            if let Some(d) = escape(&mut i) {
                out.push(d);
            }
        } else {
            out.push(c);
            i += 1;
        }
    }
    let out = out.to_lowercase();
    if out.contains("@import") {
        return true;
    }
    let mut rest = out.as_str();
    while let Some(p) = rest.find("url(") {
        let arg = rest[p + 4..].trim_start().trim_start_matches('"').trim_start();
        if !arg.starts_with("data:") {
            return true;
        }
        rest = &rest[p + 4..];
    }
    strings.iter().any(|s| !s.starts_with("data:") && (s.contains("://") || s.starts_with("//")))
}

/// The name shown in Settings for a stored stylesheet.
pub fn css_display_name(name: &str) -> String {
    let n: String = name.trim().chars().filter(|c| !c.is_control()).take(60).collect();
    if n.is_empty() { "theme.css".into() } else { n }
}

/// Validates a stylesheet and stores it at `path`.
pub fn write_break_css(path: &Path, text: &str) -> Result<(), String> {
    let css = validate_css(text)?;
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    std::fs::write(path, css).map_err(|e| e.to_string())
}

/// Forgets the stored stylesheet, if any.
pub fn remove_break_css(path: &Path) {
    let _ = std::fs::remove_file(path);
}

// ------------------------------------------------------------ backup / restore

/// Format version of an exported `.expanse.json` file.
pub const BACKUP_VERSION: u32 = 1;
/// Largest backup file we write or parse (it embeds audio and an image).
pub const BACKUP_MAX_BYTES: usize = 80_000_000;
const BACKUP_TOO_LARGE: &str = "That backup is too large.";

struct BackupJsonWriter(Vec<u8>);

impl std::io::Write for BackupJsonWriter {
    fn write(&mut self, chunk: &[u8]) -> std::io::Result<usize> {
        if chunk.len() > BACKUP_MAX_BYTES - self.0.len() {
            return Err(std::io::Error::other(BACKUP_TOO_LARGE));
        }
        self.0.extend_from_slice(chunk);
        Ok(chunk.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

pub fn valid_sound_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 40 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct BackupSound {
    pub id: String,
    pub name: String,
    pub data_url: String,
}

/// Everything in a settings backup: the settings plus the user's own files.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Backup {
    /// Format version; 0 means "not an Expanse backup".
    pub expanse_backup: u32,
    pub app_version: String,
    pub settings: Settings,
    /// The custom break background, as a data URL.
    pub background: Option<String>,
    pub sounds: Vec<BackupSound>,
    /// The break screen stylesheet, if one is set.
    pub css: Option<String>,
    #[cfg(target_os = "macos")]
    #[serde(skip)]
    pub(crate) has_video_playback_preference: bool,
}

/// Parses and sanitises a backup. Errors are English keys translated by the UI.
pub fn parse_backup(text: &str) -> Result<Backup, String> {
    const NOT_BACKUP: &str = "That isn't an Expanse settings file.";
    if text.len() > BACKUP_MAX_BYTES {
        return Err(BACKUP_TOO_LARGE.into());
    }
    let value: serde_json::Value = serde_json::from_str(text).map_err(|_| NOT_BACKUP.to_string())?;
    let version = value
        .get("expanse_backup")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(0);
    if version == 0 || !value.get("settings").map(|s| s.is_object()).unwrap_or(false) {
        return Err(NOT_BACKUP.into());
    }
    if version > BACKUP_VERSION as u64 {
        return Err("This backup was made by a newer version of Expanse. Update Expanse and try again.".into());
    }
    #[cfg(target_os = "macos")]
    let has_video_playback_preference = value["settings"].get("video_playback_presence").is_some();
    let mut b: Backup = serde_json::from_value(value).map_err(|_| NOT_BACKUP.to_string())?;
    #[cfg(target_os = "macos")]
    {
        b.has_video_playback_preference = has_video_playback_preference;
    }
    b.sanitize();
    Ok(b)
}

impl Backup {
    #[cfg(target_os = "macos")]
    pub(crate) fn preserve_unspecified_playback_preference(&mut self, current: &Settings) {
        if !self.has_video_playback_preference {
            self.settings.video_playback_presence = current.video_playback_presence;
        }
    }

    /// Encodes a backup without writing past the size limit accepted on restore.
    pub fn to_json(&self) -> Result<String, String> {
        let mut output = BackupJsonWriter(Vec::new());
        serde_json::to_writer_pretty(&mut output, self).map_err(|error| {
            if error.is_io() {
                BACKUP_TOO_LARGE.into()
            } else {
                error.to_string()
            }
        })?;
        String::from_utf8(output.0).map_err(|error| error.to_string())
    }

    /// Drops what can't be used and keeps every reference consistent.
    fn sanitize(&mut self) {
        let s = &mut self.settings;
        s.migrate();
        s.wellness.custom.truncate(5);
        // keep only sounds that came with a valid id and real audio
        let mut seen = HashSet::new();
        self.sounds.retain(|c| {
            valid_sound_id(&c.id)
                && (c.data_url.starts_with("data:audio/") || c.data_url.starts_with("data:video/"))
                && seen.insert(c.id.clone())
        });
        let ids: HashSet<&str> = self.sounds.iter().map(|c| c.id.as_str()).collect();
        s.custom_sounds = self
            .sounds
            .iter()
            .map(|c| CustomSound { id: c.id.clone(), name: c.name.trim().chars().take(60).collect() })
            .collect();
        let known = |key: &str| key.strip_prefix("file:").map(|id| ids.contains(id)).unwrap_or(true);
        if !known(&s.sound) {
            s.sound = "chime".into();
        }
        let w = &mut s.wellness;
        for r in std::iter::once(&mut w.posture).chain(std::iter::once(&mut w.blink)).chain(w.custom.iter_mut()) {
            if !known(&r.sound) {
                r.sound = "none".into();
            }
        }
        if !self.background.as_deref().map(|b| b.starts_with("data:image/")).unwrap_or(false) {
            self.background = None;
        }
        s.has_image = self.background.is_some();
        if !s.has_image && s.background == "image" {
            s.background = "blur".into();
        }
        self.css = self.css.as_deref().and_then(|c| validate_css(c).ok());
        s.break_css = if self.css.is_some() { css_display_name(&s.break_css) } else { String::new() };
        // they already went through setup, and a skipped update means nothing on another machine
        s.onboarded = true;
        s.skipped_update = String::new();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn backup_json(settings_extra: &str, top_extra: &str) -> String {
        format!(r#"{{"expanse_backup":1,"settings":{{"work_mins":33{settings_extra}}}{top_extra}}}"#)
    }

    #[test]
    fn new_backup_round_trips_current_settings_and_asset_references() {
        let settings = Settings {
            mode: "custom".into(),
            work_mins: 43,
            break_secs: 38,
            haptics: true,
            exercises: true,
            exercises_short: true,
            prebreak_style: "card".into(),
            background: "image".into(),
            has_image: true,
            break_css: "my-theme.css".into(),
            sound: "file:my_sound".into(),
            custom_sounds: vec![CustomSound {
                id: "my_sound".into(),
                name: "Chime".into(),
            }],
            smart: SmartPause {
                fullscreen_action: "notify".into(),
                screen_share: false,
                ..SmartPause::default()
            },
            office_hours: OfficeHours { enabled: true, ..OfficeHours::default() },
            planned: vec![PlannedBreak { duration_mins: 17, ..PlannedBreak::default() }],
            wellness: Wellness {
                reset_after_break: true,
                custom: vec![Reminder { sound: "file:my_sound".into(), sticky: true, ..Reminder::default() }],
                ..Wellness::default()
            },
            focus: Focus { merge_window_mins: 7, ..Focus::default() },
            shortcuts: Shortcuts { take_break: "CmdOrCtrl+Alt+B".into(), ..Shortcuts::default() },
            evening: Evening { enabled: true, dim: 0, ..Evening::default() },
            tray_countdown: false,
            tray_icon_countdown: true,
            launch_at_login: false,
            theme: "dark".into(),
            language: "zh".into(),
            verbose_logging: true,
            onboarded: true,
            ..Settings::default()
        };
        let original = Backup {
            expanse_backup: BACKUP_VERSION,
            app_version: env!("CARGO_PKG_VERSION").into(),
            settings,
            background: Some("data:image/png;base64,AAAA".into()),
            sounds: vec![BackupSound {
                id: "my_sound".into(),
                name: "Chime".into(),
                data_url: "data:audio/mpeg;base64,AAAA".into(),
            }],
            css: Some(".title{color:red}".into()),
            #[cfg(target_os = "macos")]
            has_video_playback_preference: true,
        };
        let text = original.to_json().unwrap();
        let imported = parse_backup(&text).unwrap();
        assert_eq!(
            serde_json::to_value(imported).unwrap(),
            serde_json::to_value(original).unwrap(),
        );
    }

    #[test]
    fn export_cannot_create_a_backup_larger_than_the_import_limit() {
        let sounds: Vec<_> = (0..7)
            .map(|i| BackupSound {
                id: format!("sound{i}"),
                name: format!("Sound {i}"),
                data_url: format!("data:audio/mpeg;base64,{}", "AAAA".repeat(2_874_990)),
            })
            .collect();
        let settings = Settings {
            custom_sounds: sounds
                .iter()
                .map(|sound| CustomSound { id: sound.id.clone(), name: sound.name.clone() })
                .collect(),
            ..Settings::default()
        };
        let backup = Backup { expanse_backup: BACKUP_VERSION, settings, sounds, ..Backup::default() };
        assert_eq!(backup.to_json().unwrap_err(), BACKUP_TOO_LARGE);
    }

    #[test]
    fn valid_backup_fills_missing_fields_with_defaults() {
        let b = parse_backup(&backup_json("", "")).unwrap();
        assert_eq!(b.settings.work_mins, 33);
        assert_eq!(b.settings.break_secs, Settings::default().break_secs);
        assert!(b.settings.onboarded);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn playback_preference_distinguishes_missing_from_an_explicit_choice() {
        assert!(!Settings::default().video_playback_presence);
        let current = Settings { video_playback_presence: true, ..Settings::default() };
        let mut old = parse_backup(&backup_json("", "")).unwrap();
        old.preserve_unspecified_playback_preference(&current);
        assert!(old.settings.video_playback_presence);

        let mut disabled = parse_backup(&backup_json(r#","video_playback_presence":false"#, "")).unwrap();
        disabled.preserve_unspecified_playback_preference(&current);
        assert!(!disabled.settings.video_playback_presence);

        let mut enabled = parse_backup(&backup_json(r#","video_playback_presence":true"#, "")).unwrap();
        enabled.preserve_unspecified_playback_preference(&Settings::default());
        assert!(enabled.settings.video_playback_presence);
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn playback_preference_is_omitted_from_non_mac_backups() {
        let imported = parse_backup(&backup_json(r#","video_playback_presence":true"#, "")).unwrap();
        assert!(!imported.to_json().unwrap().contains("video_playback_presence"));
    }

    #[test]
    fn exercises_are_off_for_settings_files_that_predate_them() {
        let b = parse_backup(&backup_json("", "")).unwrap();
        assert!(!b.settings.exercises && !b.settings.exercises_short);
    }

    #[test]
    fn rejects_non_backups_and_newer_versions() {
        assert!(parse_backup("not json").is_err());
        assert!(parse_backup("{}").is_err());
        assert!(parse_backup(r#"{"work_mins":10}"#).is_err());
        assert!(parse_backup(r#"{"expanse_backup":1}"#).is_err());
        assert!(parse_backup(r#"{"expanse_backup":1,"settings":5}"#).is_err());
        assert!(parse_backup(r#"{"expanse_backup":99,"settings":{}}"#).is_err());
        assert!(parse_backup(r#"{"expanse_backup":1,"settings":{"work_mins":"x"}}"#).is_err());
    }

    #[test]
    fn migrates_old_icons_and_caps_custom_reminders() {
        let many = (0..8).map(|i| format!(r#"{{"id":"c{i}","icon":"💧"}}"#)).collect::<Vec<_>>().join(",");
        let b = parse_backup(&backup_json(&format!(r#","wellness":{{"custom":[{many}]}}"#), "")).unwrap();
        assert_eq!(b.settings.wellness.custom.len(), 5);
        assert_eq!(b.settings.wellness.custom[0].icon, "notifications");
    }

    #[test]
    fn sounds_are_validated_and_dangling_references_fall_back() {
        let json = r#"{"expanse_backup":1,
            "settings":{"sound":"file:s1","wellness":{"posture":{"sound":"file:gone"}},
                        "custom_sounds":[{"id":"ghost","name":"x"}]},
            "sounds":[{"id":"s1","name":"Bell","data_url":"data:audio/mpeg;base64,AAAA"},
                      {"id":"../evil","name":"x","data_url":"data:audio/mpeg;base64,AAAA"},
                      {"id":"s2","name":"x","data_url":"data:text/html;base64,AAAA"}]}"#;
        let b = parse_backup(json).unwrap();
        assert_eq!(b.sounds.len(), 1);
        assert_eq!(b.settings.custom_sounds.len(), 1);
        assert_eq!(b.settings.sound, "file:s1");
        assert_eq!(b.settings.wellness.posture.sound, "none");
    }

    #[test]
    fn shortcuts_start_unset() {
        let s = Settings::default();
        assert!(s.shortcuts.take_break.is_empty() && s.shortcuts.toggle_pause.is_empty() && s.shortcuts.skip_break.is_empty());
        assert!(s.shortcuts_opt_in);
    }

    #[test]
    fn old_default_shortcuts_are_cleared_once_custom_ones_stay() {
        let old = r#"{"shortcuts":{"take_break":"CmdOrCtrl+Alt+B","toggle_pause":"CmdOrCtrl+Alt+P","skip_break":"CmdOrCtrl+Shift+K"}}"#;
        let mut s: Settings = serde_json::from_str(old).unwrap();
        assert!(!s.shortcuts_opt_in);
        s.migrate();
        assert_eq!(s.shortcuts.take_break, "");
        assert_eq!(s.shortcuts.toggle_pause, "");
        assert_eq!(s.shortcuts.skip_break, "CmdOrCtrl+Shift+K");
        // after migrating, picking an old default on purpose sticks
        s.shortcuts.toggle_pause = "CmdOrCtrl+Alt+P".into();
        let mut again: Settings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        again.migrate();
        assert_eq!(again.shortcuts.toggle_pause, "CmdOrCtrl+Alt+P");
    }

    #[test]
    fn image_background_needs_an_embedded_image() {
        let b = parse_backup(&backup_json(r#","background":"image","has_image":true"#, "")).unwrap();
        assert!(!b.settings.has_image);
        assert_eq!(b.settings.background, "blur");
        let top = r#","background":"data:image/png;base64,AAAA""#;
        let b = parse_backup(&backup_json(r#","background":"image""#, top)).unwrap();
        assert!(b.settings.has_image);
        assert_eq!(b.settings.background, "image");
    }

    #[test]
    fn css_is_size_limited_and_must_look_like_css() {
        assert_eq!(validate_css("\u{feff}.title { color: red }").unwrap(), ".title { color: red }");
        assert!(validate_css("<!-- --> .sub { opacity: 1 }").is_ok());
        assert!(validate_css("").is_err());
        assert!(validate_css("  \n ").is_err());
        assert!(validate_css("<html><script>alert(1)</script>").is_err());
        assert!(validate_css("a\0b").is_err());
        let big = format!(".pill{{}}{}", " ".repeat(CSS_MAX_BYTES));
        assert!(validate_css(&big).is_err());
        let just_fits = format!(".pill{{}}{}", " ".repeat(CSS_MAX_BYTES - 8));
        assert!(validate_css(&just_fits).is_ok());
    }

    #[test]
    fn css_that_loads_other_files_is_rejected() {
        let bad = [
            "@import 'https://example.com/a.css';",
            "@IMPORT url(theme2.css);",
            "@\\69mport 'x.css';",
            ".a{background:url(http://example.com/a.png)}",
            ".a{background:URL( 'https://example.com/a.png' )}",
            ".a{background:url(\"//example.com/a.png\")}",
            ".a{background:url(foo.png)}",
            ".a{background:u\\72l(http://example.com/a.png)}",
            ".a{background:u\\000072 l(http://example.com/a.png)}",
            "@font-face{font-family:x;src:url(https://example.com/f.woff2)}",
            ".a{background-image:image-set(\"https://example.com/a.png\" 1x)}",
            // a "comment" inside a string doesn't hide what follows
            ".a{content:\"/*\"} .b{background:url(http://example.com/x)} .c{content:\"*/\"}",
        ];
        for css in bad {
            assert!(validate_css(css).is_err(), "should reject: {css}");
        }
        let good = [
            "/* url(http://example.com/a.png) and @import in a comment */ .a{color:red}",
            ".a{background:url(data:image/png;base64,AAAA)}",
            ".a{background:url( \"DATA:image/svg+xml;utf8,<svg xmlns='http://www.w3.org/2000/svg'/>\" )}",
            "@font-face{font-family:x;src:url('data:font/woff2;base64,AAAA')}",
            ".a::before{content:\"\\2022\"}",
        ];
        for css in good {
            assert!(validate_css(css).is_ok(), "should accept: {css}");
        }
        // import revalidates: a backup carrying such a theme loses it
        let b = parse_backup(&backup_json(r#","break_css":"x.css""#, r#","css":"@import 'https://example.com/x.css';""#)).unwrap();
        assert!(b.css.is_none());
        assert_eq!(b.settings.break_css, "");
    }

    #[test]
    fn css_display_names_are_trimmed_and_never_empty() {
        assert_eq!(css_display_name("  ocean.css "), "ocean.css");
        assert_eq!(css_display_name(""), "theme.css");
        assert_eq!(css_display_name("a\nb"), "ab");
        assert_eq!(css_display_name(&"x".repeat(100)).len(), 60);
    }

    #[test]
    fn break_css_can_be_stored_and_reset() {
        let dir = std::env::temp_dir().join(format!("expanse-css-test-{}", std::process::id()));
        let path = dir.join("break-theme.css");
        assert!(write_break_css(&path, "").is_err());
        assert!(!path.exists());
        write_break_css(&path, ".time { color: gold }").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), ".time { color: gold }");
        remove_break_css(&path);
        assert!(!path.exists());
        remove_break_css(&path); // resetting twice is fine
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn backup_css_is_validated_and_keeps_the_setting_consistent() {
        let b = parse_backup(&backup_json(r#","break_css":"ocean.css""#, r#","css":".title{color:red}""#)).unwrap();
        assert_eq!(b.css.as_deref(), Some(".title{color:red}"));
        assert_eq!(b.settings.break_css, "ocean.css");
        // a name without a stylesheet is dropped
        let b = parse_backup(&backup_json(r#","break_css":"ocean.css""#, "")).unwrap();
        assert!(b.css.is_none());
        assert_eq!(b.settings.break_css, "");
        // so is a stylesheet that fails validation
        let b = parse_backup(&backup_json(r#","break_css":"x.css""#, r#","css":"<html>""#)).unwrap();
        assert!(b.css.is_none());
        assert_eq!(b.settings.break_css, "");
        // a stylesheet without a name gets a default one
        let b = parse_backup(&backup_json("", r#","css":".sub{}""#)).unwrap();
        assert_eq!(b.settings.break_css, "theme.css");
    }
}
