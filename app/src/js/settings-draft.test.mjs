import test from "node:test";
import assert from "node:assert/strict";
import { mergeSettingsDraft } from "./settings-draft.js";

test("a remote setting refresh preserves unsaved changes and independent nested fields", () => {
  const base = { work: 20, focus: { work: 25, rest: 5 } };
  const draft = { work: 20, focus: { work: 15, rest: 5 } };
  const latest = { work: 35, focus: { work: 40, rest: 10 } };
  const result = mergeSettingsDraft(base, draft, latest);
  assert.deepEqual(result, { work: 35, focus: { work: 15, rest: 10 } });
  result.focus.rest = 12;
  assert.equal(latest.focus.rest, 10);
});

test("stable reminder IDs retain independent edits and authoritative deletions", () => {
  const first = { id: "a", title: "A", every: 20 }, second = { id: "b" }, third = { id: "c" };
  const base = { custom: [first, second, third] };
  const draft = { custom: [{ ...first, every: 5 }, { ...third, title: "C" }, { id: "local" }] };
  const latest = { custom: [{ id: "remote" }, { ...first, title: "new" }, second] };
  assert.deepEqual(mergeSettingsDraft(base, draft, latest), {
    custom: [{ id: "remote" }, { id: "a", title: "new", every: 5 }, { id: "local" }],
  });
});

test("weekday checkboxes and edits made during an earlier write survive acknowledgment", () => {
  const desired = { interval: 20, days: [false, false], theme: "dark" };
  const editedAgain = { interval: 30, days: [false, true], theme: "dark" };
  const accepted = { interval: 20, days: [true, false], theme: "light" };
  assert.deepEqual(mergeSettingsDraft(desired, editedAgain, accepted),
    { interval: 30, days: [true, true], theme: "light" });
});

test("concurrent sound imports keep both IDs without resurrecting removed sounds", () => {
  const a = { id: "a", name: "A" }, b = { id: "b", name: "B" }, c = { id: "c", name: "C" };
  assert.deepEqual(mergeSettingsDraft({ custom_sounds: [a] }, { custom_sounds: [b] }, { custom_sounds: [a, c] }),
    { custom_sounds: [c, b] });
});

test("rejoining adopts a merged value over an already saved offline value and keeps pending edits", () => {
  const savedOffline = { work_mins: 25, break_secs: 20, theme: "dark" };
  const draft = { ...savedOffline, break_secs: 30 };
  const reconciled = { work_mins: 35, break_secs: 20, theme: "light" };
  assert.deepEqual(mergeSettingsDraft(savedOffline, draft, reconciled),
    { work_mins: 35, break_secs: 30, theme: "light" });
});
