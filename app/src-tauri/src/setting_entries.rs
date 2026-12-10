//! Versioned setting leaves merge independently on the host and on reconnecting devices.
//! Fixed objects have named leaves. Lists with durable IDs have an entry per item, a
//! separate order, and null tombstones. Other ordered lists are single settings.

use crate::lan_state::{SharedConfig, MAX_ACTIVE_CUSTOM_REMINDERS, MAX_ACTIVE_PLANNED_BREAKS};
use crate::settings::{valid_sound_id, Settings};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::cmp::Ordering;
use std::collections::{BTreeMap, HashSet};

pub(crate) const CSS_SETTING_KEY: &str = "break_css";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    value: Value,
    revision: u64,
    modified_at_ms: i64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    writer_device_id: String,
}

impl Entry {
    fn new(value: Value, version: SettingVersion) -> Self {
        Self {
            value,
            revision: version.revision,
            modified_at_ms: version.modified_at_ms,
            writer_device_id: version.writer_device_id,
        }
    }

    fn order(&self) -> (u64, i64, &str) {
        (self.revision, self.modified_at_ms, &self.writer_device_id)
    }

    fn compare(&self, current: &Self, key: &str) -> Ordering {
        if key == CSS_SETTING_KEY {
            // An older offline stylesheet must not win because it was edited
            // more times before reconnecting. The existing order breaks ties.
            let by_time = self.modified_at_ms.cmp(&current.modified_at_ms);
            if by_time != Ordering::Equal {
                return by_time;
            }
        }
        self.order().cmp(&current.order())
    }

    fn version(&self) -> SettingVersion {
        SettingVersion {
            revision: self.revision,
            modified_at_ms: self.modified_at_ms,
            writer_device_id: self.writer_device_id.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettingVersion {
    pub revision: u64,
    pub modified_at_ms: i64,
    #[serde(default)]
    pub writer_device_id: String,
}

impl SettingVersion {
    pub fn next(previous_revision: u64, modified_at_ms: i64, writer: &str) -> Result<Self, String> {
        if writer.is_empty() || writer.len() > 128 {
            return Err("Invalid setting writer".into());
        }
        Ok(Self {
            revision: previous_revision
                .checked_add(1)
                .ok_or("Settings revision exhausted")?,
            modified_at_ms,
            writer_device_id: writer.into(),
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SettingEntries(BTreeMap<String, Entry>);

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct LocalSettingVersions(BTreeMap<String, SettingVersion>);

impl LocalSettingVersions {
    pub fn record(
        &mut self,
        before: &Settings,
        after: &Settings,
        modified_at_ms: i64,
        writer: &str,
    ) -> Result<usize, String> {
        let delta = difference(&fields(before, true), &fields(after, true));
        let next: BTreeMap<_, _> = delta
            .into_keys()
            .map(|key| {
                let previous = self.0.get(&key).map_or(0, |version| version.revision);
                Ok((key, SettingVersion::next(previous, modified_at_ms, writer)?))
            })
            .collect::<Result<_, String>>()?;
        let count = next.len();
        self.0.extend(next);
        Ok(count)
    }

    pub fn adopt_shared(&mut self, entries: &SettingEntries) {
        self.0.extend(
            entries
                .0
                .iter()
                .map(|(key, entry)| (key.clone(), entry.version())),
        );
    }

    pub fn seed_shared(&self, settings: &Settings, now: i64) -> SettingEntries {
        let mut entries = SettingEntries::from_settings(settings, 1, now);
        for (key, entry) in &mut entries.0 {
            if let Some(version) = self.0.get(key) {
                *entry = Entry::new(entry.value.clone(), version.clone());
            }
        }
        entries
    }
}

// Adding a field to Settings must not accidentally export commands, paths or local state.
const SHARED_ROOTS: &[&str] = &[
    "mode",
    "work_mins",
    "break_secs",
    "long_enabled",
    "long_mins",
    "long_every",
    "skip_difficulty",
    "wait_while_typing",
    "allow_end_early",
    "lock_on_break",
    "pause_media",
    "exercises",
    "exercises_short",
    "prebreak_enabled",
    "prebreak_secs",
    "prebreak_visible_secs",
    "prebreak_style",
    "messages",
    "break_style",
    "background",
    "gradient",
    "has_image",
    CSS_SETTING_KEY,
    "texture",
    "sound_enabled",
    "sound",
    "volume",
    "haptics",
    "idle_reset_mins",
    "video_playback_presence",
    "smart",
    "office_hours",
    "planned",
    "wellness",
    "focus",
    "shortcuts",
    "evening",
    "launch_at_login",
    "theme",
    "verbose_logging",
    "tray_countdown",
    "tray_icon_countdown",
    "language",
    "custom_sounds",
];

const ID_LISTS: &[&str] = &["planned", "wellness.custom", "custom_sounds"];

fn list_id(item: &Value) -> Option<&str> {
    item.get("id")?
        .as_str()
        .filter(|id| !id.is_empty() && id.len() <= 128)
}

// A '#' separates the known list name from the entire opaque ID (which may itself
// contain '#' or '.'). The order entry cannot collide with an item key.
fn list_fields(path: &str, array: &Value) -> Option<BTreeMap<String, Value>> {
    let mut entries = BTreeMap::new();
    let mut order = Vec::new();
    for item in array.as_array()? {
        let id = list_id(item)?;
        if entries
            .insert(format!("{path}#{id}"), item.clone())
            .is_some()
        {
            return None;
        }
        order.push(Value::from(id));
    }
    entries.insert(format!("{path}@order"), Value::Array(order));
    Some(entries)
}

fn settings_json(settings: &Settings) -> Value {
    serde_json::to_value(settings).expect("Settings only contains JSON-serializable fields")
}

fn fields(settings: &Settings, include_private: bool) -> BTreeMap<String, Value> {
    fn flatten(path: String, value: Value, out: &mut BTreeMap<String, Value>) {
        if ID_LISTS.contains(&path.as_str()) {
            if let Some(entries) = list_fields(&path, &value) {
                out.extend(entries);
                return;
            }
        }
        match value {
            Value::Object(children) => {
                for (name, child) in children {
                    flatten(format!("{path}.{name}"), child, out);
                }
            }
            leaf => {
                out.insert(path, leaf);
            }
        }
    }
    let mut out = BTreeMap::new();
    for (key, value) in settings_json(settings).as_object_mut().unwrap() {
        if include_private || SHARED_ROOTS.contains(&key.as_str()) {
            flatten(key.clone(), value.take(), &mut out);
        }
    }
    out
}

pub fn changes(base: &Settings, desired: &Settings) -> BTreeMap<String, Value> {
    difference(&fields(base, false), &fields(desired, false))
}

fn difference(
    previous: &BTreeMap<String, Value>,
    next: &BTreeMap<String, Value>,
) -> BTreeMap<String, Value> {
    let mut result: BTreeMap<_, _> = next
        .iter()
        .filter(|(key, value)| previous.get(*key) != Some(*value))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    for key in previous
        .keys()
        .filter(|key| key.contains('#') && !next.contains_key(*key))
    {
        result.insert(key.clone(), Value::Null);
    }
    result
}

impl SettingEntries {
    pub fn from_settings(settings: &Settings, revision: u64, modified_at_ms: i64) -> Self {
        Self(
            fields(settings, false)
                .into_iter()
                .map(|(key, value)| {
                    (
                        key,
                        Entry {
                            value,
                            revision,
                            modified_at_ms,
                            writer_device_id: String::new(),
                        },
                    )
                })
                .collect(),
        )
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn updated_at(&self) -> i64 {
        self.0.values().map(|e| e.modified_at_ms).max().unwrap_or(0)
    }

    fn entry(&self, key: &str) -> Option<&Entry> {
        self.0.get(key).or_else(|| {
            if let Some(path) = key.strip_suffix("@order").filter(|p| ID_LISTS.contains(p)) {
                return self.0.get(path);
            }
            let (path, id) = key.split_once('#').filter(|(p, _)| ID_LISTS.contains(p))?;
            let legacy = self.0.get(path)?;
            legacy
                .value
                .as_array()?
                .iter()
                .any(|item| list_id(item) == Some(id))
                .then_some(legacy)
        })
    }

    pub fn version(&self, key: &str) -> Option<SettingVersion> {
        self.entry(key).map(Entry::version)
    }

    pub fn winning_version(&self, incoming: &Self, key: &str) -> Option<SettingVersion> {
        let proposed = incoming.entry(key)?;
        self.entry(key).is_none_or(|current| proposed.compare(current, key).is_gt())
            .then(|| proposed.version())
    }

    pub fn written_by(&self, writer: &str) -> bool {
        !writer.is_empty()
            && self.0.iter().all(|(key, entry)| {
                !ID_LISTS.contains(&key.as_str())
                    && entry.revision > 0
                    && entry.writer_device_id == writer
            })
    }

    pub fn version_changes(
        &self,
        changes: BTreeMap<String, Value>,
        modified_at_ms: i64,
        writer: &str,
    ) -> Result<Self, String> {
        changes
            .into_iter()
            .map(|(key, value)| {
                let previous = self.entry(&key);
                let saved_at = match previous {
                    Some(entry) if key == CSS_SETTING_KEY && modified_at_ms <= entry.modified_at_ms => {
                        // This save follows the previous version already seen on
                        // this device, even if its wall clock moved backwards.
                        entry.modified_at_ms.checked_add(1).ok_or("CSS save timestamp exhausted")?
                    }
                    _ => modified_at_ms,
                };
                let revision = previous.map_or(0, |entry| entry.revision);
                let version = SettingVersion::next(revision, saved_at, writer)?;
                Ok((key, Entry::new(value, version)))
            })
            .collect::<Result<_, String>>()
            .map(Self)
    }

    pub fn apply_to(&self, local: &mut Settings) -> Result<(), String> {
        let updated = apply_values(local, self.0.iter().map(|(key, entry)| (key, &entry.value)))?;
        *local = updated;
        Ok(())
    }

    fn expand_legacy_lists(&mut self) -> Result<(), String> {
        for &path in ID_LISTS {
            if let Some(legacy) = self.0.remove(path) {
                let list =
                    list_fields(path, &legacy.value).ok_or("Invalid legacy settings list")?;
                for (key, value) in list {
                    if self
                        .0
                        .insert(key, Entry::new(value, legacy.version()))
                        .is_some()
                    {
                        return Err(format!("Mixed list encodings: {path}"));
                    }
                }
            }
        }
        Ok(())
    }

    /// Merge sparse entries already validated as part of their full Settings.
    pub fn extend_newer(&mut self, incoming: &Self) -> Result<bool, String> {
        let mut winners = Vec::new();
        for (key, proposed) in &incoming.0 {
            if let Some(current) = self.0.get(key) {
                match proposed.compare(current, key) {
                    Ordering::Less => continue,
                    Ordering::Equal if proposed.value == current.value => continue,
                    Ordering::Equal => {
                        return Err("Conflicting values for one setting version".into())
                    }
                    Ordering::Greater => {}
                }
            }
            winners.push((key.clone(), proposed.clone()));
        }
        let changed = !winners.is_empty();
        self.0.extend(winners);
        Ok(changed)
    }

    pub fn merge_versioned(&mut self, incoming: &Self) -> Result<bool, String> {
        if incoming.is_empty() {
            return Ok(false);
        }
        let mut next = self.clone();
        next.expand_legacy_lists()?;
        let mut incoming = incoming.clone();
        incoming.expand_legacy_lists()?;
        if !next.extend_newer(&incoming)? {
            return Ok(false);
        }
        next.apply_to(&mut Settings::default())?;
        *self = next;
        Ok(true)
    }

    pub fn retain_newer_than(&mut self, known: &Self) {
        self.0.retain(|key, proposed| {
            known
                .entry(key)
                .is_none_or(|current| proposed.compare(current, key).is_gt())
        });
    }

    pub fn retain(&mut self, mut keep: impl FnMut(&str) -> bool) {
        self.0.retain(|key, _| keep(key));
    }
}

fn apply_values<'a>(
    local: &Settings,
    values: impl IntoIterator<Item = (&'a String, &'a Value)>,
) -> Result<Settings, String> {
    let mut doc = settings_json(local);
    let mut lists = BTreeMap::<&str, ListUpdate>::new();
    let mut legacy_lists = HashSet::new();
    for (key, value) in values {
        if let Some((path, id)) = key.split_once('#') {
            if !ID_LISTS.contains(&path)
                || id.is_empty()
                || id.len() > 128
                || (path == "custom_sounds" && !valid_sound_id(id))
            {
                return Err(format!("Invalid list item key: {key}"));
            }
            if !value.is_null() && list_id(value) != Some(id) {
                return Err(format!("Mismatched list item ID: {key}"));
            }
            lists.entry(path).or_default().items.insert(id, value);
            continue;
        }
        if let Some(path) = key.strip_suffix("@order").filter(|p| ID_LISTS.contains(p)) {
            let order: Vec<String> =
                serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;
            let mut unique = HashSet::new();
            if !order
                .iter()
                .all(|id| !id.is_empty() && id.len() <= 128 && unique.insert(id))
            {
                return Err(format!("Invalid list order: {key}"));
            }
            lists.entry(path).or_default().order = Some(order);
            continue;
        }
        if ID_LISTS.contains(&key.as_str()) {
            if list_fields(key, value).is_none() {
                return Err(format!("Invalid whole-list setting: {key}"));
            }
            legacy_lists.insert(key.as_str());
        }
        if !SHARED_ROOTS.contains(&key.split('.').next().unwrap_or("")) {
            return Err(format!("Unknown shared setting: {key}"));
        }
        let slot = key
            .split('.')
            .try_fold(&mut doc, |node, field| node.get_mut(field))
            .filter(|leaf| !leaf.is_object())
            .ok_or_else(|| format!("Unknown shared setting: {key}"))?;
        *slot = value.clone();
    }
    for (path, update) in lists {
        if legacy_lists.contains(path) {
            return Err(format!("Mixed list encodings: {path}"));
        }
        let slot = path
            .split('.')
            .try_fold(&mut doc, |node, name| node.get_mut(name))
            .unwrap();
        update.apply(slot)?;
    }
    let mut result: Settings =
        serde_json::from_value(doc.clone()).map_err(|e| format!("Invalid shared settings: {e}"))?;
    // Settings accepts missing keys from old local files. Network edits to a list of
    // structs must contain complete typed items, including no unrecognized fields.
    let normalized = settings_json(&result);
    for path in ["/planned", "/wellness/custom", "/custom_sounds"] {
        if doc.pointer(path) != normalized.pointer(path) {
            return Err(format!("Invalid list item in shared setting {path}"));
        }
    }
    if !SharedConfig::validate_settings(&result) || !(0.0..=1.0).contains(&result.volume) {
        return Err("Invalid shared settings".into());
    }
    let mut ids = HashSet::new();
    if result
        .custom_sounds
        .iter()
        .any(|s| !valid_sound_id(&s.id) || !ids.insert(&s.id))
    {
        return Err("Invalid or duplicate custom sound ID".into());
    }
    let reminder_sounds = [&result.wellness.posture, &result.wellness.blink]
        .into_iter()
        .chain(&result.wellness.custom)
        .map(|r| r.sound.as_str());
    let sound_keys = std::iter::once(result.sound.as_str()).chain(reminder_sounds);
    if sound_keys
        .filter_map(|s| s.strip_prefix("file:"))
        .any(|id| !valid_sound_id(id))
    {
        return Err("Invalid custom sound reference".into());
    }
    if result.break_css.contains(['/', '\\']) || result.break_css.chars().any(char::is_control) {
        return Err("The stylesheet preference must be a display name".into());
    }
    // Concurrent additions keep their versions and fill the active slots in merged list order.
    result.planned.truncate(MAX_ACTIVE_PLANNED_BREAKS);
    result.wellness.custom.truncate(MAX_ACTIVE_CUSTOM_REMINDERS);
    Ok(result)
}

#[derive(Default)]
struct ListUpdate<'a> {
    items: BTreeMap<&'a str, &'a Value>,
    order: Option<Vec<String>>,
}

impl ListUpdate<'_> {
    fn apply(self, slot: &mut Value) -> Result<(), String> {
        let list = slot.as_array_mut().ok_or("Invalid list setting")?;
        let preferred = self.order.unwrap_or_default();
        if preferred
            .iter()
            .any(|id| !self.items.contains_key(id.as_str()))
        {
            return Err("Incomplete setting list snapshot".into());
        }
        let mut values: BTreeMap<_, _> = self
            .items
            .into_iter()
            .filter(|(_, value)| !value.is_null())
            .collect();
        let mut ordered = Vec::with_capacity(values.len());
        ordered.extend(
            preferred
                .iter()
                .filter_map(|id| values.remove(id.as_str()))
                .cloned(),
        );
        ordered.extend(values.into_values().cloned());
        *list = ordered;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn edit(
        known: &SettingEntries,
        base: &Settings,
        desired: &Settings,
        time: i64,
        writer: &str,
    ) -> SettingEntries {
        known
            .version_changes(changes(base, desired), time, writer)
            .unwrap()
    }

    fn revision_of(entries: &SettingEntries, key: &str) -> Option<u64> {
        entries.version(key).map(|version| version.revision)
    }

    #[test]
    fn disjoint_nested_edits_preserve_each_fields_version_and_local_settings() {
        let base = Settings::default();
        let mut host = SettingEntries::from_settings(&base, 1, 100);
        let mut a = base.clone();
        a.smart.meetings = false;
        a.volume = 0.25;
        a.hooks.on_break_end = "device A hook".into();
        let mut b = base.clone();
        b.smart.screen_share = false;
        let a = edit(&host, &base, &a, 110, "device-a");
        let b = edit(&host, &base, &b, 120, "device-b");
        assert!(host.merge_versioned(&a).unwrap());
        assert!(host.merge_versioned(&b).unwrap());
        let mut local = base.clone();
        local.hooks.on_break_end = "device B hook".into();
        local.onboarded = true;
        host.apply_to(&mut local).unwrap();
        assert!(!local.smart.meetings && !local.smart.screen_share && local.onboarded);
        assert_eq!(local.volume, 0.25);
        assert_eq!(local.hooks.on_break_end, "device B hook");
        assert_eq!(revision_of(&host, "smart.meetings"), Some(2));
        assert_eq!(revision_of(&host, "smart.screen_share"), Some(2));
        assert_eq!(revision_of(&host, "smart.apps"), Some(1));
        assert_eq!(host.updated_at(), 120);
        assert!(!host.merge_versioned(&a).unwrap());
        assert_eq!(host.updated_at(), 120);
        assert!(host.version("hooks.on_break_end").is_none());
    }

    #[test]
    fn rejects_an_entire_transaction_before_changing_a_field() {
        let mut entries = SettingEntries::from_settings(&Settings::default(), 1, 20);
        let original = serde_json::to_value(&entries).unwrap();
        for (key, value) in [
            ("hooks.on_break_start", json!("anything")),
            ("onboarded", json!(true)),
            ("smart", json!({})),
            ("smart.unknown", json!(1)),
            ("focus.work_mins", json!("25")),
            ("work_mins", json!(-1)),
            ("planned", json!([{"id": "lunch"}])),
            (
                "custom_sounds",
                json!([{"id": "../outside", "name": "example"}]),
            ),
            ("sound", json!("file:../outside")),
        ] {
            let changes = BTreeMap::from([("theme".into(), json!("dark")), (key.into(), value)]);
            let changes = entries.version_changes(changes, 25, "device-b").unwrap();
            assert!(entries.merge_versioned(&changes).is_err(), "{key}");
            assert_eq!(serde_json::to_value(&entries).unwrap(), original);
        }
    }

    #[test]
    fn conflicts_compare_revision_then_actual_time_then_writer() {
        let base = SettingEntries::from_settings(&Settings::default(), 7, 280);
        let change = |known: &SettingEntries, value, time, writer| {
            known
                .version_changes(
                    BTreeMap::from([("work_mins".into(), json!(value))]),
                    time,
                    writer,
                )
                .unwrap()
        };
        let a = change(&base, 24, 390, "device-a");
        let b1 = change(&base, 23, 385, "device-b");
        let mut offline = base.clone();
        offline.merge_versioned(&b1).unwrap();
        let b2 = change(&offline, 25, 275, "device-b");
        let a2 = change(&offline, 30, 275, "device-a");
        let mut pending: SettingEntries =
            serde_json::from_value(serde_json::to_value(&b2).unwrap()).unwrap();
        assert_eq!(pending.version("work_mins"), b2.version("work_mins"));

        let mut group = base.clone();
        assert!(group.merge_versioned(&a).unwrap());
        assert!(!group.merge_versioned(&b1).unwrap());
        assert!(group.merge_versioned(&a2).unwrap());
        pending.retain_newer_than(&group);
        assert_eq!(pending.len(), 1);
        assert!(group.merge_versioned(&pending).unwrap());
        let mut settings = Settings::default();
        group.apply_to(&mut settings).unwrap();
        assert_eq!(settings.work_mins, 25);
        assert_eq!(group.version("work_mins"), b2.version("work_mins"));
        assert_eq!(revision_of(&group, "work_mins"), Some(9));
        assert_eq!(group.version("work_mins").unwrap().modified_at_ms, 275);
        pending.retain_newer_than(&group);
        assert!(pending.is_empty());
        assert!(!group.merge_versioned(&a2).unwrap());
    }

    #[test]
    fn three_devices_keep_independent_edits_regardless_of_delivery_order() {
        let base = Settings::default();
        let snapshot = SettingEntries::from_settings(&base, 1, 100);
        let mut host = base.clone();
        host.work_mins = 33;
        let mut first = base.clone();
        first.break_secs = 45;
        let mut second = base.clone();
        second.focus.work_mins = 41;
        let updates = [
            edit(&snapshot, &base, &host, 110, "host"),
            edit(&snapshot, &base, &first, 110, "first-client"),
            edit(&snapshot, &base, &second, 110, "second-client"),
        ];
        for order in [
            [0, 1, 2],
            [0, 2, 1],
            [1, 0, 2],
            [1, 2, 0],
            [2, 0, 1],
            [2, 1, 0],
        ] {
            let mut merged = snapshot.clone();
            for index in order {
                assert!(merged.merge_versioned(&updates[index]).unwrap());
            }
            let mut settings = base.clone();
            settings.hooks.on_break_end = "local hook".into();
            merged.apply_to(&mut settings).unwrap();
            assert_eq!(
                (
                    settings.work_mins,
                    settings.break_secs,
                    settings.focus.work_mins
                ),
                (33, 45, 41)
            );
            assert_eq!(settings.hooks.on_break_end, "local hook");
            for (index, key) in ["work_mins", "break_secs", "focus.work_mins"]
                .into_iter()
                .enumerate()
            {
                assert_eq!(merged.version(key), updates[index].version(key));
            }
        }
    }

    #[test]
    fn two_persisted_offline_queues_converge_with_a_conflicting_host_edit() {
        let base = Settings::default();
        let snapshot = SettingEntries::from_settings(&base, 7, 100);
        let mut host = base.clone();
        host.work_mins = 35;
        host.volume = 0.4;
        let mut first = base.clone();
        first.work_mins = 45;
        first.break_secs = 42;
        let mut second = base.clone();
        second.work_mins = 55;
        second.focus.work_mins = 37;

        let mut host_entries = snapshot.clone();
        host_entries
            .merge_versioned(&edit(&snapshot, &base, &host, 110, "device-a"))
            .unwrap();
        let first_pending = edit(&snapshot, &base, &first, 120, "device-b");
        let second_pending = edit(&snapshot, &base, &second, 120, "device-c");
        let storage = tempfile::tempdir().unwrap();
        let first_path = storage.path().join("first-pending.json");
        let second_path = storage.path().join("second-pending.json");
        crate::lan_state::write(&first_path, &first_pending).unwrap();
        crate::lan_state::write(&second_path, &second_pending).unwrap();

        for paths in [[&first_path, &second_path], [&second_path, &first_path]] {
            let mut merged = host_entries.clone();
            for path in paths {
                let mut pending: SettingEntries = crate::lan_state::read(path).unwrap();
                pending.retain_newer_than(&merged);
                assert!(!pending.is_empty());
                assert!(merged.merge_versioned(&pending).unwrap());
            }
            let mut settings = base.clone();
            merged.apply_to(&mut settings).unwrap();
            assert_eq!(
                (
                    settings.work_mins,
                    settings.break_secs,
                    settings.focus.work_mins
                ),
                (55, 42, 37)
            );
            assert_eq!(settings.volume, 0.4);
            assert_eq!(
                merged.version("work_mins"),
                second_pending.version("work_mins")
            );

            for path in paths {
                let mut pending: SettingEntries = crate::lan_state::read(path).unwrap();
                pending.retain_newer_than(&merged);
                assert!(pending.is_empty());
            }
        }
    }

    #[test]
    fn local_modifications_record_metadata_for_private_and_shared_leaves() {
        let old = Settings::default();
        let mut desired = old.clone();
        desired.work_mins = 25;
        desired.hooks.on_break_start = "local only".into();
        let mut versions = LocalSettingVersions::default();
        assert_eq!(versions.record(&old, &desired, 120, "device-b").unwrap(), 2);
        let restored: LocalSettingVersions =
            serde_json::from_value(serde_json::to_value(&versions).unwrap()).unwrap();
        assert_eq!(restored.0["work_mins"].revision, 1);
        assert_eq!(restored.0["hooks.on_break_start"].modified_at_ms, 120);
        let entries = SettingEntries::from_settings(&desired, 5, 100);
        versions.adopt_shared(&entries);
        assert_eq!(versions.0["work_mins"].revision, 5);
        assert_eq!(versions.0["hooks.on_break_start"].revision, 1);
    }

    #[test]
    fn stale_list_edits_preserve_other_ids_and_leave_a_versioned_tombstone() {
        use crate::settings::PlannedBreak;
        let item = |id: &str| PlannedBreak {
            id: id.into(),
            ..PlannedBreak::default()
        };
        let mut base = Settings::default();
        base.planned = vec![item("walk"), item("lunch")];
        let mut a = base.clone();
        a.planned[0].title = "Take a walk".into();
        a.planned.push(item("snack#1"));
        let mut b = base.clone();
        b.planned.remove(1);
        b.planned.push(item("apple"));
        let mut host = SettingEntries::from_settings(&base, 1, 100);
        let a = edit(&host, &base, &a, 110, "device-a");
        let b = edit(&host, &base, &b, 120, "device-b");
        let mut reverse = host.clone();
        assert!(host.merge_versioned(&a).unwrap());
        assert!(host.merge_versioned(&b).unwrap());
        assert!(reverse.merge_versioned(&b).unwrap());
        assert!(reverse.merge_versioned(&a).unwrap());
        assert_eq!(
            serde_json::to_value(&host).unwrap(),
            serde_json::to_value(&reverse).unwrap()
        );
        let mut applied = base.clone();
        host.apply_to(&mut applied).unwrap();
        assert_eq!(
            applied
                .planned
                .iter()
                .map(|p| p.id.as_str())
                .collect::<Vec<_>>(),
            ["walk", "apple", "snack#1"]
        );
        assert_eq!(applied.planned[0].title, "Take a walk");
        assert_eq!(revision_of(&host, "planned#walk"), Some(2));
        assert_eq!(revision_of(&host, "planned#snack#1"), Some(1));
        assert_eq!(revision_of(&host, "planned#lunch"), Some(2));
        assert!(host.0["planned#lunch"].value.is_null());
        let mut reorder = applied.clone();
        reorder.planned.swap(1, 2);
        let edit = changes(&applied, &reorder);
        assert_eq!(
            edit.keys().map(String::as_str).collect::<Vec<_>>(),
            ["planned@order"]
        );
        let edit = host.version_changes(edit, 130, "device-a").unwrap();
        assert!(host.merge_versioned(&edit).unwrap());
        host.apply_to(&mut applied).unwrap();
        assert_eq!(applied.planned[1].id, "snack#1");
        assert_eq!(revision_of(&host, "planned#apple"), Some(1));
    }

    #[test]
    fn concurrent_additions_above_active_caps_fill_later_vacancies() {
        use crate::settings::{PlannedBreak, Reminder};
        let plan = |id: &str| PlannedBreak {
            id: id.into(),
            ..PlannedBreak::default()
        };
        let reminder = |id: &str| Reminder {
            id: id.into(),
            ..Reminder::default()
        };
        let mut base = Settings::default();
        base.planned = (1..MAX_ACTIVE_PLANNED_BREAKS)
            .map(|i| plan(&format!("plan-{i}")))
            .collect();
        base.wellness.custom = (1..MAX_ACTIVE_CUSTOM_REMINDERS)
            .map(|i| reminder(&format!("reminder-{i}")))
            .collect();

        let mut entries = SettingEntries::from_settings(&base, 1, 100);
        let mut a = base.clone();
        a.planned.push(plan("plan-a"));
        a.wellness.custom.push(reminder("reminder-a"));
        let mut b = base.clone();
        b.planned.push(plan("plan-b"));
        b.wellness.custom.push(reminder("reminder-b"));
        let a = edit(&entries, &base, &a, 110, "device-a");
        let b = edit(&entries, &base, &b, 120, "device-b");
        assert!(entries.merge_versioned(&a).unwrap());
        assert!(entries.merge_versioned(&b).unwrap());

        let mut restored: SettingEntries =
            serde_json::from_value(serde_json::to_value(&entries).unwrap()).unwrap();
        let mut active = Settings::default();
        restored.apply_to(&mut active).unwrap();
        assert_eq!(active.planned.len(), MAX_ACTIVE_PLANNED_BREAKS);
        assert_eq!(active.planned.last().unwrap().id, "plan-b");
        assert_eq!(active.wellness.custom.len(), MAX_ACTIVE_CUSTOM_REMINDERS);
        assert_eq!(active.wellness.custom.last().unwrap().id, "reminder-b");
        assert_eq!(
            restored.version("planned#plan-a"),
            a.version("planned#plan-a")
        );
        assert_eq!(
            restored.version("wellness.custom#reminder-a"),
            a.version("wellness.custom#reminder-a")
        );

        let mut desired = active.clone();
        desired.planned.remove(0);
        desired.wellness.custom.remove(0);
        let deletion = edit(&restored, &active, &desired, 130, "device-b");
        assert!(restored.merge_versioned(&deletion).unwrap());
        restored.apply_to(&mut active).unwrap();
        assert_eq!(active.planned.len(), MAX_ACTIVE_PLANNED_BREAKS);
        assert_eq!(active.planned.last().unwrap().id, "plan-a");
        assert_eq!(active.wellness.custom.len(), MAX_ACTIVE_CUSTOM_REMINDERS);
        assert_eq!(active.wellness.custom.last().unwrap().id, "reminder-a");
    }

    #[test]
    fn an_invalid_entry_is_rejected_even_when_all_active_slots_are_full() {
        use crate::settings::{PlannedBreak, Reminder};
        let mut base = Settings::default();
        base.planned = (0..MAX_ACTIVE_PLANNED_BREAKS)
            .map(|i| PlannedBreak {
                id: format!("plan-{i}"),
                ..PlannedBreak::default()
            })
            .collect();
        base.wellness.custom = (0..MAX_ACTIVE_CUSTOM_REMINDERS)
            .map(|i| Reminder {
                id: format!("reminder-{i}"),
                ..Reminder::default()
            })
            .collect();

        let mut entries = SettingEntries::from_settings(&base, 1, 100);
        let invalid_plan = PlannedBreak {
            id: "bad".into(),
            time: "bad".into(),
            ..PlannedBreak::default()
        };
        let invalid_reminder = Reminder {
            id: "bad".into(),
            sound: "file:../outside".into(),
            ..Reminder::default()
        };
        for (key, value) in [
            ("planned#bad", json!(invalid_plan)),
            ("wellness.custom#bad", json!(invalid_reminder)),
        ] {
            // With no ordering edit, the invalid ID sorts after the preferred active IDs.
            let edit = entries
                .version_changes(BTreeMap::from([(key.into(), value)]), 110, "device-a")
                .unwrap();
            assert!(entries.merge_versioned(&edit).is_err());
            assert!(entries.version(key).is_none());
        }
    }

    #[test]
    fn existing_whole_lists_migrate_without_hiding_or_reversioning_unchanged_items() {
        let base = Settings::default();
        let mut entries = SettingEntries::from_settings(&base, 3, 40);
        entries.0.remove("custom_sounds@order");
        entries.0.insert(
            "custom_sounds".into(),
            Entry {
                value: json!([{"id":"bell","name":"My bell"}]),
                revision: 3,
                modified_at_ms: 40,
                writer_device_id: String::new(),
            },
        );
        let mut local = base.clone();
        entries.apply_to(&mut local).unwrap();
        assert_eq!(local.custom_sounds[0].id, "bell");
        let mut desired = local.clone();
        desired.theme = "dark".into();
        let edit = edit(&entries, &local, &desired, 50, "device-a");
        assert!(entries.merge_versioned(&edit).unwrap());
        assert_eq!(revision_of(&entries, "custom_sounds#bell"), Some(3));
        assert!(entries.version("custom_sounds").is_none());
        entries.apply_to(&mut local).unwrap();
        assert_eq!(local.custom_sounds.len(), 1);
    }

    #[test]
    fn malformed_item_or_snapshot_is_rejected_atomically() {
        let mut entries = SettingEntries::from_settings(&Settings::default(), 5, 100);
        for (key, invalid) in [
            ("wellness.custom#foo", json!({"id":"bar"})),
            ("planned#lunch", json!({"id":"lunch"})),
            (
                "custom_sounds#bell",
                json!({"id":"bell","name":"bell","path":"/other"}),
            ),
            ("custom_sounds#../bad", Value::Null),
            ("wellness.custom@order", json!(["foo", "foo"])),
        ] {
            let edit = BTreeMap::from([(key.into(), invalid)]);
            let edit = entries.version_changes(edit, 120, "device-b").unwrap();
            assert!(entries.merge_versioned(&edit).is_err(), "{key}");
        }
        entries.0.get_mut("planned@order").unwrap().value = json!(["missing"]);
        let mut local = Settings::default();
        local.theme = "dark".into();
        assert!(entries.apply_to(&mut local).is_err());
        assert_eq!(local.theme, "dark");
    }

    #[test]
    fn css_uses_the_latest_save_time_but_other_settings_keep_revision_priority() {
        let base = Settings::default();
        let initial = SettingEntries::from_settings(&base, 1, 10);
        let older_history = SettingEntries::from_settings(&base, 40, 90);
        let second_history = SettingEntries::from_settings(&base, 12, 180);
        let update = |known: &SettingEntries, filename, work_mins, time, writer| {
            known
                .version_changes(
                    BTreeMap::from([
                        ("break_css".into(), json!(filename)),
                        ("work_mins".into(), json!(work_mins)),
                    ]),
                    time,
                    writer,
                )
                .unwrap()
        };
        let old = update(&older_history, "old.css", 30, 100, "device-a");
        let middle = update(&second_history, "middle.css", 40, 200, "device-b");
        let latest = update(&initial, "latest.css", 50, 300, "device-c");

        for order in [
            [&old, &middle, &latest],
            [&old, &latest, &middle],
            [&middle, &old, &latest],
            [&middle, &latest, &old],
            [&latest, &old, &middle],
            [&latest, &middle, &old],
        ] {
            let mut merged = initial.clone();
            for incoming in order {
                merged.merge_versioned(incoming).unwrap();
            }
            let mut settings = base.clone();
            merged.apply_to(&mut settings).unwrap();
            assert_eq!(settings.break_css, "latest.css");
            assert_eq!(settings.work_mins, 30);
            assert_eq!(merged.version("break_css"), latest.version("break_css"));
            assert_eq!(merged.version("work_mins"), old.version("work_mins"));
        }

        // A reconnecting peer drops its stale stylesheet but may still have an
        // independent settings edit with a higher revision than the host's.
        let mut host = initial.clone();
        host.merge_versioned(&latest).unwrap();
        let mut pending = old.clone();
        pending.retain_newer_than(&host);
        assert!(pending.version("break_css").is_none());
        assert_eq!(pending.version("work_mins"), old.version("work_mins"));

        let mut host = initial.clone();
        host.merge_versioned(&old).unwrap();
        let mut pending = latest.clone();
        pending.retain_newer_than(&host);
        assert_eq!(pending.version("break_css"), latest.version("break_css"));
        assert!(pending.version("work_mins").is_none());
    }

    #[test]
    fn a_newer_css_clear_prevents_an_older_offline_stylesheet_from_returning() {
        let mut base = Settings::default();
        base.break_css = "original.css".into();
        let initial = SettingEntries::from_settings(&base, 1, 10);
        let offline = SettingEntries::from_settings(&base, 100, 100)
            .version_changes(
                BTreeMap::from([("break_css".into(), json!("offline.css"))]),
                200,
                "offline-device",
            )
            .unwrap();
        let clear = initial
            .version_changes(
                BTreeMap::from([("break_css".into(), json!(""))]),
                300,
                "online-device",
            )
            .unwrap();
        for order in [[&offline, &clear], [&clear, &offline]] {
            let mut merged = initial.clone();
            for incoming in order {
                merged.merge_versioned(incoming).unwrap();
            }
            let mut settings = base.clone();
            merged.apply_to(&mut settings).unwrap();
            assert!(settings.break_css.is_empty());
            assert_eq!(merged.version("break_css"), clear.version("break_css"));
            let mut pending = offline.clone();
            pending.retain_newer_than(&merged);
            assert!(pending.is_empty());
        }
    }

    #[test]
    fn a_causally_later_local_css_save_survives_a_clock_rollback() {
        let mut base = Settings::default();
        let mut known = SettingEntries::from_settings(&base, 1, 10);
        let first = known
            .version_changes(
                BTreeMap::from([("break_css".into(), json!("first.css"))]),
                300,
                "device-a",
            )
            .unwrap();
        known.merge_versioned(&first).unwrap();
        let second = known
            .version_changes(
                BTreeMap::from([("break_css".into(), json!("second.css"))]),
                200,
                "device-a",
            )
            .unwrap();
        assert!(known.merge_versioned(&second).unwrap());
        assert!(!known.merge_versioned(&first).unwrap());
        known.apply_to(&mut base).unwrap();
        assert_eq!(base.break_css, "second.css");
    }
}
