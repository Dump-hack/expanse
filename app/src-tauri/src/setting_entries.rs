//! A host transaction can update several leaves without overwriting unrelated preferences.
//! Fixed objects have named leaves. Lists with durable IDs have an entry per item, a
//! separate order, and null tombstones. Other ordered lists are single settings.

use crate::lan_state::SharedConfig;
use crate::settings::{valid_sound_id, Settings};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    value: Value,
    revision: u64,
    modified_at_ms: i64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SettingEntries(BTreeMap<String, Entry>);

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
    "break_css",
    "texture",
    "sound_enabled",
    "sound",
    "volume",
    "haptics",
    "idle_reset_mins",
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

fn fields(settings: &Settings) -> BTreeMap<String, Value> {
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
        if SHARED_ROOTS.contains(&key.as_str()) {
            flatten(key.clone(), value.take(), &mut out);
        }
    }
    out
}

pub fn changes(base: &Settings, desired: &Settings) -> BTreeMap<String, Value> {
    let previous = fields(base);
    let next = fields(desired);
    let mut result = difference(&previous, &next);
    for list in ID_LISTS {
        let order_key = format!("{list}@order");
        let Some(order) = result.get(&order_key).and_then(Value::as_array) else {
            continue;
        };
        let before = previous
            .get(&order_key)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str);
        let after: Vec<_> = order.iter().filter_map(Value::as_str).collect();
        // For a plain insert/delete, a stale sender's ordering must not move another
        // Mac's newly added items. Send an explicit order only when it is needed.
        let mut added: std::collections::BTreeSet<_> = after.iter().copied().collect();
        let mut implicit: Vec<_> = before.filter(|id| added.remove(id)).collect();
        implicit.extend(added);
        if implicit == after {
            result.remove(&order_key);
        }
    }
    result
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
            fields(settings)
                .into_iter()
                .map(|(key, value)| {
                    (
                        key,
                        Entry {
                            value,
                            revision,
                            modified_at_ms,
                        },
                    )
                })
                .collect(),
        )
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn updated_at(&self) -> i64 {
        self.0.values().map(|e| e.modified_at_ms).max().unwrap_or(0)
    }

    #[cfg(test)]
    fn revision_of(&self, key: &str) -> Option<u64> {
        self.0.get(key).map(|e| e.revision)
    }

    pub fn apply_to(&self, local: &mut Settings) -> Result<(), String> {
        let updated = apply_values(
            local,
            self.0.iter().map(|(key, entry)| (key, &entry.value)),
            true,
        )?;
        *local = updated;
        Ok(())
    }

    pub fn merge(
        &mut self,
        changes: BTreeMap<String, Value>,
        revision: u64,
        modified_at_ms: i64,
    ) -> Result<bool, String> {
        if changes.is_empty() {
            return Ok(false);
        }
        let mut current = Settings::default();
        self.apply_to(&mut current)?;
        let desired = apply_values(&current, changes.iter(), false)?;
        let delta = difference(&fields(&current), &fields(&desired));
        if delta.is_empty() {
            return Ok(false);
        }
        if self
            .0
            .values()
            .any(|e| revision <= e.revision || modified_at_ms < e.modified_at_ms)
        {
            return Err("Settings transaction is older than the host settings".into());
        }
        // Convert legacy aggregate list entries without changing revisions of untouched items.
        for &path in ID_LISTS {
            if let Some(legacy) = self.0.remove(path) {
                for (key, value) in list_fields(path, &legacy.value).expect("validated list") {
                    self.0.insert(
                        key,
                        Entry {
                            value,
                            revision: legacy.revision,
                            modified_at_ms: legacy.modified_at_ms,
                        },
                    );
                }
            }
        }
        for (key, value) in delta {
            self.0.insert(
                key,
                Entry {
                    value,
                    revision,
                    modified_at_ms,
                },
            );
        }
        Ok(true)
    }
}

fn apply_values<'a>(
    local: &Settings,
    values: impl IntoIterator<Item = (&'a String, &'a Value)>,
    snapshot: bool,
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
            if !snapshot || list_fields(key, value).is_none() {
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
        update.apply(slot, snapshot)?;
    }
    let result: Settings =
        serde_json::from_value(doc.clone()).map_err(|e| format!("Invalid shared settings: {e}"))?;
    // Settings accepts missing keys from old local files. Network edits to a list of
    // structs must contain complete typed items, including no unrecognized fields.
    let normalized = settings_json(&result);
    for path in ["/planned", "/wellness/custom", "/custom_sounds"] {
        if doc.pointer(path) != normalized.pointer(path) {
            return Err(format!("Invalid list item in shared setting {path}"));
        }
    }
    if result.wellness.custom.len() > 5
        || !SharedConfig::from_settings(&result).validate()
        || !(0.0..=1.0).contains(&result.volume)
    {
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
    let sound_keys = std::iter::once(result.sound.as_str())
        .chain(result.all_reminders().into_iter().map(|r| r.sound.as_str()));
    if sound_keys
        .filter_map(|s| s.strip_prefix("file:"))
        .any(|id| !valid_sound_id(id))
    {
        return Err("Invalid custom sound reference".into());
    }
    if result.break_css.contains(['/', '\\']) || result.break_css.chars().any(char::is_control) {
        return Err("The stylesheet preference must be a display name".into());
    }
    Ok(result)
}

#[derive(Default)]
struct ListUpdate<'a> {
    items: BTreeMap<&'a str, &'a Value>,
    order: Option<Vec<String>>,
}

impl ListUpdate<'_> {
    fn apply(self, slot: &mut Value, snapshot: bool) -> Result<(), String> {
        let old = slot.as_array_mut().ok_or("Invalid list setting")?;
        let mut values = BTreeMap::new();
        let mut old_order = Vec::new();
        if !snapshot {
            for item in old.drain(..) {
                let id = list_id(&item)
                    .ok_or("Invalid item in stored list")?
                    .to_owned();
                old_order.push(id.clone());
                values.insert(id, item);
            }
        }
        for (id, value) in self.items {
            if value.is_null() {
                values.remove(id);
            } else {
                values.insert(id.to_owned(), value.clone());
            }
        }
        let preferred = self.order.unwrap_or_default();
        if snapshot
            && (preferred.len() != values.len()
                || preferred.iter().any(|id| !values.contains_key(id)))
        {
            return Err("Incomplete setting list snapshot".into());
        }
        let mut ordered = Vec::with_capacity(values.len());
        for id in preferred.into_iter().chain(old_order) {
            if let Some(item) = values.remove(&id) {
                ordered.push(item);
            }
        }
        ordered.extend(values.into_values());
        *old = ordered;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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
        assert!(host.merge(changes(&base, &a), 2, 110).unwrap());
        assert!(host.merge(changes(&base, &b), 3, 120).unwrap());
        let mut local = base.clone();
        local.hooks.on_break_end = "device B hook".into();
        local.onboarded = true;
        host.apply_to(&mut local).unwrap();
        assert!(!local.smart.meetings && !local.smart.screen_share && local.onboarded);
        assert_eq!(local.volume, 0.25);
        assert_eq!(local.hooks.on_break_end, "device B hook");
        assert_eq!(host.revision_of("smart.meetings"), Some(2));
        assert_eq!(host.revision_of("smart.screen_share"), Some(3));
        assert_eq!(host.revision_of("smart.apps"), Some(1));
        assert_eq!(host.updated_at(), 120);
        assert!(!host.merge(changes(&base, &a), 4, 130).unwrap());
        assert_eq!(host.updated_at(), 120);
        assert!(host.revision_of("hooks.on_break_end").is_none());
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
            assert!(entries.merge(changes, 2, 25).is_err(), "{key}");
            assert_eq!(serde_json::to_value(&entries).unwrap(), original);
        }
    }

    #[test]
    fn older_transaction_is_rejected_and_imported_entries_keep_host_metadata() {
        let mut base = Settings::default();
        base.prebreak_style = "card".into();
        let mut entries = SettingEntries::from_settings(&base, 7, 280);
        let edit = || BTreeMap::from([("prebreak_style".into(), json!("cursor"))]);
        assert!(entries.merge(edit(), 7, 281).is_err());
        assert!(entries.merge(edit(), 8, 279).is_err());
        let restored: SettingEntries =
            serde_json::from_value(serde_json::to_value(entries).unwrap()).unwrap();
        assert_eq!(restored.revision_of("prebreak_style"), Some(7));
        assert_eq!(restored.updated_at(), 280);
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
        assert!(host.merge(changes(&base, &a), 2, 110).unwrap());
        assert!(host.merge(changes(&base, &b), 3, 120).unwrap());
        let mut applied = base.clone();
        host.apply_to(&mut applied).unwrap();
        assert_eq!(
            applied
                .planned
                .iter()
                .map(|p| p.id.as_str())
                .collect::<Vec<_>>(),
            ["walk", "snack#1", "apple"]
        );
        assert_eq!(applied.planned[0].title, "Take a walk");
        assert_eq!(host.revision_of("planned#walk"), Some(2));
        assert_eq!(host.revision_of("planned#snack#1"), Some(2));
        assert_eq!(host.revision_of("planned#lunch"), Some(3));
        assert!(host.0["planned#lunch"].value.is_null());
        let mut reorder = applied.clone();
        reorder.planned.swap(1, 2);
        let edit = changes(&applied, &reorder);
        assert_eq!(
            edit.keys().map(String::as_str).collect::<Vec<_>>(),
            ["planned@order"]
        );
        assert!(host.merge(edit, 4, 130).unwrap());
        host.apply_to(&mut applied).unwrap();
        assert_eq!(applied.planned[1].id, "apple");
        assert_eq!(host.revision_of("planned#apple"), Some(3));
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
            },
        );
        let mut local = base.clone();
        entries.apply_to(&mut local).unwrap();
        assert_eq!(local.custom_sounds[0].id, "bell");
        let mut desired = local.clone();
        desired.theme = "dark".into();
        assert!(entries.merge(changes(&local, &desired), 4, 50).unwrap());
        assert_eq!(entries.revision_of("custom_sounds#bell"), Some(3));
        assert!(entries.revision_of("custom_sounds").is_none());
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
            assert!(entries.merge(edit, 6, 120).is_err(), "{key}");
        }
        entries.0.get_mut("planned@order").unwrap().value = json!(["missing"]);
        let mut local = Settings::default();
        local.theme = "dark".into();
        assert!(entries.apply_to(&mut local).is_err());
        assert_eq!(local.theme, "dark");
    }
}
