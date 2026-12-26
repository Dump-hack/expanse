import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";
import vm from "node:vm";

const html = await readFile(new URL("../prebreak.html", import.meta.url), "utf8");
const page = html.match(/<script type="module">([\s\S]*?)<\/script>/)[1].replace(/^\s*import [^\n]+;/gm, "");

async function openCard(action, nextBreak = 1200, { preview = true, lead = 60 } = {}) {
  const buttons = [...html.matchAll(/<button [^>]*data-snooze="(\d+)"/g)]
    .map(([, snooze]) => ({ dataset: { snooze } }));
  const elements = {
    card: { offsetWidth: 400, offsetHeight: 126, addEventListener() {} },
    badge: {}, msg: {}, count: {}, now: {},
    skip: { addEventListener(type, fn) { this["on" + type] = fn; } },
  };
  const sizes = [];
  await vm.runInNewContext(`(async () => { ${page} })()`, {
    window: { __TAURI__: { window: { getCurrentWindow: () => ({ label: preview ? "prebreak-preview" : "prebreak" }) } } },
    document: { getElementById: id => elements[id], querySelectorAll: () => buttons },
    ResizeObserver: class { observe() {} },
    applyTheme() {}, initI18n() {}, applyI18n() {}, t: key => key,
    clockBadge() {}, setClock() {}, listen() {}, setTimeout() {}, clearTimeout() {},
    action,
    invoke: async (name, args) => {
      if (name === "get_settings") return { prebreak_secs: lead, prebreak_visible_secs: 20 };
      if (name === "get_state") return { phase: "working", prebreak_secs: lead, next_break_in: nextBreak };
      if (name === "fit_window") sizes.push([args.width, args.height]);
    },
  });
  const click = id => (elements[id] ?? buttons.find(b => b.dataset.snooze === id))
    .onclick({ stopPropagation() {} });
  return { click, sizes };
}

for (const [id, name, arg] of [
  ["skip", "skip"], ["now", "start_now"], ["1", "snooze", 1], ["5", "snooze", 5], ["15", "snooze", 15],
]) {
  test(`preview closes after successful ${name} ${arg ?? ""}`, async () => {
    const calls = [];
    const { click, sizes } = await openCard(async (name, arg) => { calls.push([name, arg]); return true; });
    await click(id);
    assert.deepEqual(calls, [[name, arg]]);
    assert.deepEqual(sizes.at(-1), [0, 0]);
  });
}

test("a scheduled card waits for confirmation, ignores repeat clicks and allows retry on failure", async () => {
  let resolve, calls = 0;
  const { click, sizes } = await openCard(() => {
    calls++;
    return new Promise(done => { resolve = done; });
  }, 55, { preview: false });
  const pending = click("skip");
  click("1");
  assert.equal(calls, 1);
  resolve(false);
  await pending;
  assert.deepEqual(sizes, [[453, 179]]);
  const retry = click("5");
  resolve(true);
  await retry;
  assert.equal(calls, 2);
  assert.deepEqual(sizes.at(-1), [0, 0]);
});
