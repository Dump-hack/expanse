import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";
import vm from "node:vm";

const load = async (file) => (await readFile(new URL(file, import.meta.url), "utf8"))
  .replace(/^import [^\n]+\n/gm, "").replace(/^export /gm, "");
const currentCode = await load("./timer-ring.js") + await load("./tray-current.js");
const popoverCode = (await load("./tray-popover.js")).replace(/void start\(\);\s*$/, "acceptState;");
const afterRequests = () => new Promise(setImmediate);

function element(hidden = false) {
  const descendants = new Map();
  const attributes = new Map();
  const events = new Map();
  return {
    children: [],
    dataset: {},
    hidden,
    style: { removeProperty() {} },
    classList: { add() {}, toggle() {} },
    querySelector(selector) {
      if (!descendants.has(selector)) {
        descendants.set(selector, element(selector === ".tray-current-pause-options"));
      }
      return descendants.get(selector);
    },
    querySelectorAll(selector) {
      if (selector === "[data-add-minutes]") {
        return [1, 5, 15].map(n => {
          const button = this.querySelector(`[data-add-minutes="${n}"]`);
          button.dataset.addMinutes = String(n);
          return button;
        });
      }
      return Array.from({ length: 5 }, (_, i) => this.querySelector(`[data-pause-option="${i}"]`));
    },
    setAttribute(name, value) { attributes.set(name, value); },
    getAttribute(name) { return attributes.get(name); },
    removeAttribute(name) { attributes.delete(name); },
    addEventListener(name, callback) { events.set(name, callback); },
    click() { return events.get("click")?.(); },
    contains() { return false; },
    append(text) { this.textContent = text; },
    replaceChildren(...children) { this.children = children; },
    focus() {},
  };
}

function state({ phase = "working", session = "session-a", devices = 3, total = 4,
  connection = "connected", canAct = true, next = 600, cycle = 2, nextKind = "short" } = {}) {
  const breakId = phase === "break" ? 8 : null;
  return {
    phase, break_id: breakId,
    break: breakId ? { total_secs: 120, elapsed_secs: 2 } : null,
    next_break_in: next, interval_secs: 1200, can_extend_break: true,
    sync: { connection, devices, total_devices: total },
    tray: {
      ready: true, can_act: canAct, can_emergency_exit: !!breakId, source: "group:1",
      context: { source: "group:1", session, epoch: 1, cycle_id: cycle,
        break_id: breakId, phase, next_kind: nextKind },
    },
  };
}

function openTray(initial) {
  const card = element();
  const calls = [];
  const close = [];
  const count = { refreshes: 0 };
  let latest = initial;
  const context = vm.createContext({
    document: { querySelector: () => card, createElement: () => element() },
    window: { addEventListener() {} },
    matchMedia: () => ({ matches: true, addEventListener() {} }),
    getComputedStyle: () => ({ height: "20px" }),
    requestAnimationFrame() {},
    setTimeout() {}, clearTimeout() {},
    t: (key, fields) => key.replace(/\{(\w+)\}/g, (_, field) => fields[field]),
    tr: String,
    fmtClock: secs => String(secs),
    icon: () => "",
    dayKey: () => "2026-12-08",
    reportDate: () => new Date(),
    scoreForDay: () => ({ score: 100 }),
    createTrayStats: () => ({ render() {} }),
    invoke: async (name, args) => {
      if (name === "get_state") {
        count.refreshes++;
        return latest;
      }
      if (name === "get_stats") return { source: latest.tray.source, days: {} };
      if (name === "fit_window") close.push(args.width);
      if (name === "sync_emergency_exit") {
        calls.push({ name, context: args.trayContext, breakId: args.breakId });
        return { peer_unconfirmed: true };
      }
    },
    requestAction: (name, arg, { trayContext }) =>
      new Promise((resolve, reject) => calls.push({ name, arg, context: trayContext, resolve, reject })),
  });
  vm.runInContext(currentCode, context);
  const accept = vm.runInContext(popoverCode, context);
  accept(initial);
  const panel = card.querySelector("#tray-current");
  return {
    calls, close, count, node: (selector) => panel.querySelector(selector),
    scope: () => card.querySelector("#tray-sync-status").textContent,
    notice: () => card.querySelector("#tray-feedback").children[0]?.textContent,
    emit(next) { latest = next; accept(next); },
  };
}

test("the shared timer status updates separately from the active tray panel", () => {
  const local = { ...state(), sync: undefined };
  const tray = openTray(local);
  assert.equal(tray.scope(), "");
  tray.emit(state({ connection: "listening", devices: 1, total: 1 }));
  assert.equal(tray.scope(), "Waiting for a client");
  tray.emit(state({ connection: "connected", devices: 21, total: 21 }));
  assert.equal(tray.scope(), "Shared timer · 21/21 devices online");
  tray.emit(local);
  assert.equal(tray.scope(), "");
});

test("multidevice extensions await authority and serialize distinct rapid clicks", async () => {
  const tray = openTray(state());
  const one = tray.node('[data-add-minutes="1"]');
  const five = tray.node('[data-add-minutes="5"]');
  const take = tray.node('[data-current-action="take_break"]');
  assert.equal(tray.scope(), "Shared timer · 3/4 devices online");
  one.click();
  five.click();
  await afterRequests();
  assert.equal(tray.calls.length, 1);
  assert.equal(tray.calls[0].context.session, "session-a");
  assert.equal(tray.notice(), "Processing…");
  assert.equal(take.getAttribute("aria-disabled"), "true");
  assert.equal(tray.node(".tray-current-ring-value").textContent, "600");

  const accepted = state({ next: 660 });
  tray.emit(accepted);
  tray.calls[0].resolve(accepted.tray.context);
  await afterRequests();
  assert.deepEqual(tray.calls.map(({ arg }) => arg), [1, 5]);
  assert.equal(tray.notice(), "Processing…");
  const extended = state({ next: 960, devices: 4 });
  tray.emit(extended);
  tray.calls[1].resolve(extended.tray.context);
  await afterRequests();
  assert.equal(tray.notice(), "Delayed by 5 minutes");
  assert.equal(tray.node(".tray-current-ring-value").textContent, "960");
  assert.equal(tray.scope(), "Shared timer · 4/4 devices online");
});

test("a replacement session discards the old receipt and closes a stale pause picker", async () => {
  const initial = state();
  const tray = openTray(initial);
  const take = tray.node('[data-current-action="take_break"]');
  take.click();
  tray.emit(state({ session: "session-b", devices: 4 }));
  tray.calls[0].resolve(initial.tray.context);
  await afterRequests();
  assert.deepEqual(tray.close, []);
  assert.equal(tray.count.refreshes, 0);
  assert.equal(tray.notice(), undefined);

  const pause = tray.node('[data-current-action="pause"]');
  pause.click();
  assert.equal(pause.getAttribute("aria-expanded"), "true");
  tray.emit(state({ session: "session-b", nextKind: "long" }));
  assert.equal(pause.getAttribute("aria-expanded"), "false");
  tray.emit(state({ session: "session-b", connection: "reconnecting", canAct: false }));
  assert.equal(take.disabled, true);
  assert.equal(tray.scope(), "Shared timer reconnecting");
  tray.emit(state({ connection: "temporary_standalone", devices: 1 }));
  assert.equal(take.disabled, false);
  assert.equal(tray.scope(), "Offline · Local timer");
});

test("timeouts refresh without retry and emergency dismissal does not claim a group acknowledgment", async () => {
  const tray = openTray(state());
  tray.node('[data-current-action="skip"]').click();
  tray.calls[0].reject("Host confirmation timed out");
  await afterRequests();
  assert.equal(tray.calls.length, 1);
  assert.equal(tray.count.refreshes, 1);
  assert.deepEqual(tray.close, []);
  assert.equal(tray.notice(), "Confirmation pending. Refreshing the timer…");

  tray.emit(state({ phase: "break" }));
  const emergency = tray.node(".tray-current-emergency");
  assert.equal(emergency.querySelector("[data-action-label]").textContent, "Dismiss overlays on online devices");
  emergency.click();
  await afterRequests();
  assert.equal(tray.calls[1].breakId, 8);
  assert.equal(tray.calls[1].context.session, "session-a");
  assert.equal(tray.notice(), "Local overlay closed. Closure on other devices is unconfirmed.");
});

test("shared quick actions use the displayed target and only close after a matching take or skip receipt", async (t) => {
  const cases = [
    { name: "take_break", selector: "take_break", changes: { phase: "break", cycle: 3 }, dismiss: true },
    { name: "skip", selector: "skip", changes: { cycle: 3 }, dismiss: true },
    { name: "pause", selector: "pause", changes: { phase: "paused" }, option: 0, arg: 30 },
    { name: "pause", selector: "pause", changes: { phase: "paused" }, option: 1, arg: 60 },
    { name: "pause", selector: "pause", changes: { phase: "paused" }, option: 2, arg: 120 },
    { name: "pause_tomorrow", selector: "pause", changes: { phase: "paused" }, option: 3 },
    { name: "pause", selector: "pause", changes: { phase: "paused" }, option: 4 },
    { name: "resume", selector: "pause", initialPhase: "paused" },
    { name: "toggle_focus", selector: "toggle_focus", changes: { nextKind: "focus" } },
  ];
  for (const { name, selector, changes, initialPhase, option, arg = null, dismiss } of cases) {
    await t.test(`${name} ${arg ?? ""}`.trim(), async () => {
      const initial = state({ phase: initialPhase });
      const tray = openTray(initial);
      tray.node(`[data-current-action="${selector}"]`).click();
      if (option !== undefined) {
        tray.node(".tray-current-pause-options").querySelector(`[data-pause-option="${option}"]`).click();
      }
      assert.equal(tray.calls.length, 1);
      const request = tray.calls[0];
      assert.equal(request.name, name);
      assert.equal(request.arg, arg);
      assert.deepEqual(request.context, initial.tray.context);
      assert.deepEqual(tray.close, []);
      const result = state(changes);
      tray.emit(result);
      request.resolve(result.tray.context);
      await afterRequests();
      assert.deepEqual(tray.close, dismiss ? [0] : []);
    });
  }
});

test("timer rings start at twelve o'clock and share gradients at both sizes", () => {
  const svg = vm.runInNewContext(currentCode + "\ntimerRingSvg");
  const today = svg(60, 52);
  const tray = svg(100, 93);
  assert.match(today, /pathLength="100" d="M 60 8 A 52 52/);
  assert.match(tray, /pathLength="100" d="M 100 7 A 93 93/);
  const defs = markup => markup.match(/<defs>[\s\S]*?<\/defs>/)[0];
  assert.equal(defs(today), defs(tray));
  assert.match(today, /id="timer-work-gradient" x1="0%" y1="100%" x2="100%" y2="0%"/);
});
