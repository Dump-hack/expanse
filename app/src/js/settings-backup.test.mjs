import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import vm from "node:vm";
import { mergeSettingsDraft, sameSettings } from "./settings-draft.js";

const settingsScript = readFileSync(new URL("./settings.js", import.meta.url), "utf8")
  .replace(/^import .+;$/gm, "")
  .replace(/^init\(\);$/m, "");

async function fixture({ restore = async () => {}, saveBackup = async () => true } = {}) {
  let stored = { work_mins: 20, break_secs: 20, theme: "system" };
  const nodes = new Map();
  const timers = new Map();
  const messages = [];
  const element = selector => {
    if (!nodes.has(selector)) nodes.set(selector, { cloneNode() {} });
    return nodes.get(selector);
  };
  const context = vm.createContext({
    mergeSettingsDraft, sameSettings,
    document: {
      addEventListener() {},
      querySelector: element,
    },
    setTimeout(fn, delay) {
      const id = Symbol();
      timers.set(id, { fn, delay });
      return id;
    },
    clearTimeout(id) { timers.delete(id); },
    t: (key, values) => values ? key.replace("{e}", values.e) : key,
    tr: key => key,
    recordToast: message => messages.push(message),
    invoke: async (command, args) => {
      switch (command) {
        case "get_settings_snapshot":
          return { settings: structuredClone(stored) };
        case "save_settings":
          stored = structuredClone(args.settings);
          break;
        case "export_settings":
          return saveBackup(structuredClone(stored), args.title);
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
    refreshVisibility = refreshSummaries = relocalize = () => {};
    toast = recordToast;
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
    get messages() { return messages; },
    get exportDisabled() { return element("#exportSettings").disabled; },
    get stored() { return stored; },
  };
}

test("export sends the latest settings to the save flow and reports success only after saving", async () => {
  let dialogOpened, finishSave;
  const opened = new Promise(resolve => { dialogOpened = resolve; });
  const saved = new Promise(resolve => { finishSave = resolve; });
  const app = await fixture({ saveBackup: (settings, title) => {
    dialogOpened({ settings, title });
    return saved;
  } });
  app.edit("work_mins", 45);
  const exporting = app.exportSettings();
  const request = await opened;
  assert.equal(request.settings.work_mins, 45);
  assert.equal(request.title, "Export settings");
  assert.equal(app.exportDisabled, true);
  assert.deepEqual(app.messages, []);
  await app.exportSettings();
  finishSave(true);
  await exporting;
  assert.equal(app.exportDisabled, false);
  assert.deepEqual(app.messages, ["Settings exported"]);
});

test("canceling export produces no success message and lets the user retry", async () => {
  const app = await fixture({ saveBackup: async () => false });
  await app.exportSettings();
  assert.deepEqual(app.messages, []);
  assert.equal(app.exportDisabled, false);
});

test("export presents the write error and lets the user retry", async () => {
  const app = await fixture({ saveBackup: async () => { throw new Error("Permission denied"); } });
  await app.exportSettings();
  assert.deepEqual(app.messages, ["Couldn't save: Error: Permission denied"]);
  assert.equal(app.exportDisabled, false);
});

test("a confirmed import retains edits made while it is applying", async () => {
  let started, complete;
  const begin = new Promise(resolve => { started = resolve; });
  const finish = new Promise(resolve => { complete = resolve; });
  const app = await fixture({ restore: () => { started(); return finish; } });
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
  const app = await fixture({ restore: async () => { throw new Error("Import failed"); } });
  app.edit("work_mins", 45);
  await app.prepareImport({ work_mins: 55 });
  await app.confirmImport();
  await app.runSaveTimer();
  assert.equal(app.stored.work_mins, 45);
});
