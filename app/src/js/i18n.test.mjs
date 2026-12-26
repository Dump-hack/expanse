import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";
import { initI18n, LANGUAGES, tr } from "./i18n.js";

test("reminder text ending in h, m or s stays intact while durations and presets translate", async t => {
  globalThis.document = { documentElement: {} };
  t.after(() => { delete globalThis.document; });
  t.mock.method(globalThis, "fetch", async path => ({
    json: async () => JSON.parse(await readFile(new URL("../" + path, import.meta.url), "utf8")),
  }));
  for (const { code } of LANGUAGES) {
    await initI18n(code);
    for (const text of ["StandingStretch", "Rest your arm", "Relax your eyes", "Stretch 5m"]) {
      assert.equal(tr(text), text, code);
    }
  }
  await initI18n("zh");
  assert.equal(tr("Drink water"), "喝水");
  assert.equal(tr("1h"), "1时");
  assert.equal(tr("15m"), "15分");
  assert.equal(tr("30s"), "30秒");
  assert.equal(tr("2h 5m"), "2时5分");
});
