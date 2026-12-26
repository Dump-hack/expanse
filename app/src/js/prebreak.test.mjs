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
    card: { offsetWidth: 400, offsetHeight: 126, addEventListener() {}, classList: { contains: () => false } },
    badge: {}, msg: {}, count: {}, now: {},
    skip: { addEventListener(type, fn) { this["on" + type] = fn; } },
  };
  const sizes = [];
  const context = { source: "local", cycle_id: 4, phase: "working", next_kind: "short" };
  const state = { phase: "working", prebreak_secs: lead, next_break_in: nextBreak,
    can_extend_break: true, tray: { context, can_act: true } };
  let render;
  await vm.runInNewContext(`(async () => { ${page} })()`, {
    window: { __TAURI__: { window: { getCurrentWindow: () => ({ label: preview ? "prebreak-preview" : "prebreak" }) } } },
    document: { getElementById: id => elements[id], querySelectorAll: () => buttons },
    ResizeObserver: class { observe() {} },
    applyTheme() {}, initI18n() {}, applyI18n() {}, t: key => key,
    clockBadge() {}, setClock() {}, listen: (_, cb) => { render = cb; }, setTimeout() {}, clearTimeout() {},
    action,
    invoke: async (name, args) => {
      if (name === "get_settings") return { prebreak_secs: lead, prebreak_visible_secs: 20 };
      if (name === "get_state") return state;
      if (name === "fit_window") sizes.push([args.width, args.height]);
    },
  });
  const click = id => (elements[id] ?? buttons.find(b => b.dataset.snooze === id))
    .onclick({ stopPropagation() {} });
  return { click, sizes, context, buttons, message: elements.msg, update: patch => render({ ...state, ...patch }) };
}

const actions = [
  ["skip", "skip"], ["now", "start_now"], ["1", "extend_break_countdown", 1],
  ["5", "extend_break_countdown", 5], ["15", "extend_break_countdown", 15],
];

test("scheduled card actions target the displayed cycle and use additive tray extensions", async () => {
  for (const [id, name, arg] of actions) {
    const calls = [];
    const { click, context } = await openCard(async (cmd, minutes, opts) => {
      calls.push([cmd, minutes, opts?.trayContext]);
      return true;
    }, 55, { preview: false });
    await click(id);
    assert.deepEqual(calls, [[name, arg, context]]);
  }
});

test("a card still open after starting focus targets the updated countdown on retry", async () => {
  const sent = [];
  const { click, context, update } = await openCard(async (_, __, options) => {
    sent.push(options);
    return false;
  }, 55, { preview: false });
  await click("1");
  const next = { ...context, cycle_id: 5 };
  update({ next_break_in: 54, tray: { can_act: true, context: next } });
  await click("1");
  assert.deepEqual(sent.map(s => s.trayContext), [context, next]);
});

for (const [id, name, arg] of actions) {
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
  assert.deepEqual(sizes, [[453, 179]]);
});

test("a two-minute heads-up stays usable after +1 inside its lead and respects extension availability", async () => {
  const calls = [];
  const { click, sizes, buttons, update } = await openCard(async (_, m) => {
    calls.push(m);
    return true;
  }, 55, { preview: false, lead: 120 });
  await click("1");
  update({ next_break_in: 115 });
  assert.deepEqual(sizes, [[453, 179]]);
  await click("5");
  assert.deepEqual(calls, [1, 5]);
  update({ can_extend_break: false });
  assert.ok(buttons.every(b => b.disabled));
  update({ tray: { can_act: false } });
  assert.ok(buttons.every(b => b.disabled));
  update({});
  assert.ok(buttons.every(b => !b.disabled));
});

test("adding a minute in the last ten seconds resets the imminent break message until it is due again", async () => {
  const { click, update, message } = await openCard(async () => true, 55, { preview: false, lead: 120 });
  const initial = message.textContent;
  update({ next_break_in: 9 });
  assert.equal(message.textContent, "Starting in a few seconds.");
  await click("1");
  update({ next_break_in: 69 });
  assert.equal(message.textContent, initial);
  update({ next_break_in: 10 });
  assert.equal(message.textContent, "Starting in a few seconds.");
});
