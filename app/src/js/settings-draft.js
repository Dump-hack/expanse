// Reapply uncommitted UI edits to an accepted settings snapshot.
// Planned breaks, custom reminders and sound library records have stable IDs.
export const sameSettings = (a, b) => JSON.stringify(a) === JSON.stringify(b);

function overlay(base, draft, latest, key) {
  if (sameSettings(base, draft)) return latest;
  if (sameSettings(base, latest)) return draft;
  if (Array.isArray(draft) && Array.isArray(base) && Array.isArray(latest)) {
    if (key === "planned" || key === "custom" || key === "custom_sounds") {
      const byId = list => new Map(list.map(item => [item.id, item]));
      const before = byId(base), edits = byId(draft), incoming = byId(latest);
      const result = [];
      for (const item of latest) {
        if (!before.has(item.id)) result.push(edits.get(item.id) ?? item);
        else if (edits.has(item.id)) result.push(overlay(before.get(item.id), edits.get(item.id), item));
      }
      for (const item of draft) {
        if (!before.has(item.id) && !incoming.has(item.id)) result.push(item);
      }
      return result;
    }
    if (key === "days" && base.length === draft.length && base.length === latest.length) {
      return latest.map((v, i) => overlay(base[i], draft[i], v));
    }
    return draft;
  }
  if (draft && base && latest && typeof draft === "object" && !Array.isArray(draft)) {
    const result = { ...latest };
    for (const field of Object.keys(draft)) {
      if (!sameSettings(base[field], draft[field])) result[field] = overlay(base[field], draft[field], latest[field], field);
    }
    return result;
  }
  return draft;
}

export function mergeSettingsDraft(base, draft, latest) {
  // UI event handlers mutate settings. Never give them references into the baseline.
  return JSON.parse(JSON.stringify(overlay(base, draft, latest)));
}
