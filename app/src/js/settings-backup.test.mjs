import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import vm from "node:vm";
import { mergeSettingsDraft, sameSettings } from "./settings-draft.js";

const settingsScript = readFileSync(new URL("./settings.js", import.meta.url), "utf8")
  .replace(/^import .+;$/gm, "")
  .replace(/^init\(\);$/m, "");

async function fixture(restore = async () => {}) {
  let stored = { work_mins: 20, break_secs: 20, theme: "system" };
  const nodes = new Map();
  const timers = new Map();
  const downloads = [];
  const element = selector => {
    if (!nodes.has(selector)) nodes.set(selector, { cloneNode() {} });
    return nodes.get(selector);
  };
  const context = vm.createContext({
    Blob, mergeSettingsDraft, sameSettings,
    document: {
      addEventListener() {},
      querySelector: element,
      createElement: () => ({ click() {} }),
    },
    URL: { createObjectURL(blob) { downloads.push(blob); } },
    setTimeout(fn, delay) {
      const id = Symbol();
      timers.set(id, { fn, delay });
      return id;
    },
    clearTimeout(id) { timers.delete(id); },
    dayKey: () => "2026-12-07",
    t: key => key,
    tr: key => key,
    invoke: async (command, args) => {
      switch (command) {
        case "get_settings_snapshot":
          return { settings: structuredClone(stored) };
        case "save_settings":
          stored = structuredClone(args.settings);
          break;
        case "export_settings":
          return JSON.stringify(stored);
        case "check_backup":
          break;
        case "import_settings":
          await restore();
          stored = JSON.parse(args.text);
          return structuredClone(stored);
        default:
          throw new Error(command);
      }
    },
  });
  await vm.runInContext(settingsScript + `
    refreshVisibility = refreshSummaries = relocalize = toast = () => {};
    globalThis.edit = (key, value) => { set(key, value); save(); };
    loadSettings().then(initBackup);
  `, context);
  return {
    edit: context.edit,
    exportSettings: () => element("#exportSettings").onclick(),
    async prepareImport(data) {
      await element("#importFile").onchange({ target: { files: [{ text: async () => JSON.stringify(data) }] } });
    },
    confirmImport: () => element("#importSettings").onclick(),
    async runSaveTimer() {
      for (const [id, { fn, delay }] of timers) {
        if (delay !== 250) continue;
        timers.delete(id);
        await fn();
      }
    },
    get downloads() { return downloads; },
    get stored() { return stored; },
  };
}

test("export saves settings edited just before the backup", async () => {
  const app = await fixture();
  app.edit("work_mins", 45);
  await app.exportSettings();
  assert.equal(app.downloads.length, 1);
  assert.equal(JSON.parse(await app.downloads[0].text()).work_mins, 45);
});

test("a confirmed import retains edits made while it is applying", async () => {
  let started, complete;
  const begin = new Promise(resolve => { started = resolve; });
  const finish = new Promise(resolve => { complete = resolve; });
  const app = await fixture(() => { started(); return finish; });
  app.edit("work_mins", 45);
  await app.prepareImport({ work_mins: 55, break_secs: 20, theme: "dark" });
  const importing = app.confirmImport();
  await begin;
  app.edit("break_secs", 30);
  const saving = app.runSaveTimer();
  complete();
  await importing;
  await saving;
  assert.deepEqual(app.stored, { work_mins: 55, break_secs: 30, theme: "dark" });
});

test("failed import leaves the pending settings save in place", async () => {
  const app = await fixture(async () => { throw new Error("Import failed"); });
  app.edit("work_mins", 45);
  await app.prepareImport({ work_mins: 55 });
  await app.confirmImport();
  await app.runSaveTimer();
  assert.equal(app.stored.work_mins, 45);
});
