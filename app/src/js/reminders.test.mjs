import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";
import vm from "node:vm";

const html = await readFile(new URL("../reminders.html", import.meta.url), "utf8");
const page = html.match(/<script type="module">([\s\S]*?)<\/script>/)[1].replace(/^\s*import [^\n]+;/gm, "");

// Run the actual reminder page with the same initially hidden window as Tauri.
// No paint frame or entrance animation runs until the native window is shown.
async function openReminders(take) {
  const listeners = new Map();
  const cards = [];
  const sizes = [];
  const windowContent = {
    appendChild: el => cards.push(el),
    querySelector: () => null,
    getBoundingClientRect: () => ({ width: 320, height: 100 }),
  };
  const document = {
    getElementById: () => windowContent,
    createElement: () => ({
      appendChild() {},
      animate: () => ({ finished: new Promise(() => {}) }),
      getAnimations: () => [],
      remove() { cards.splice(cards.indexOf(this), 1); },
    }),
  };
  await vm.runInNewContext(`(async () => { ${page} })()`, {
    document, console, matchMedia: () => ({ matches: false }), requestAnimationFrame() {},
    initI18n() {}, applyTheme() {}, icon: () => "", t: text => text, tr: text => text,
    listen: (name, callback) => listeners.set(name, callback),
    invoke: async (name, args) => {
      if (name === "get_settings") return {};
      if (name === "take_reminders") return take();
      if (name === "fit_window") sizes.push([args.width, args.height]);
    },
  });
  return { cards, sizes, emit: (name, value) => listeners.get(name)(value) };
}

const reminder = (id, title) => ({ id: title, title, sticky: true, occurrence_id: id });

test("a hidden window presents sticky reminders without waiting for a paint frame or ID event", async () => {
  const { cards, sizes } = await openReminders(() => ({
    items: [reminder(18, "Water"), reminder(19, "Stretch")], active_ids: [18, 19],
  }));
  assert.deepEqual(sizes, [[320, 100]]);
  assert.equal(cards.length, 1);
  assert.match(cards[0].innerHTML, /Water/);
});

test("stale ID notifications cannot remove new cards, and completion advances the queue", async () => {
  let items = [reminder(18, "Water"), reminder(19, "Stretch")];
  let active_ids = [18, 19];
  const { cards, sizes, emit } = await openReminders(() => ({ items: items.splice(0), active_ids }));
  await emit("sync-reminders", []);
  assert.match(cards[0].innerHTML, /Water/);
  await emit("sync-reminders", [18, 19]);
  active_ids = [19];
  await emit("sync-reminders", [19]);
  assert.equal(cards.length, 1);
  assert.match(cards[0].innerHTML, /Stretch/);
  active_ids = [];
  await emit("sync-reminders", []);
  assert.equal(cards.length, 0);
  assert.deepEqual(sizes.at(-1), [0, 0]);
});

test("a queue notification during a read is consumed before the window closes", async () => {
  const local = reminder(null, "Preview");
  let take = () => ({ items: [local], active_ids: [] });
  const { cards, sizes, emit } = await openReminders(() => take());
  let finishRead;
  take = () => new Promise(resolve => { finishRead = resolve; });
  const reading = emit("reminders-updated");
  await emit("reminders-updated");
  let secondReads = 0;
  take = () => { secondReads++; return { items: [], active_ids: [] }; };
  finishRead({ items: [], active_ids: [] });
  await reading;
  assert.equal(secondReads, 1);
  assert.match(cards[0].innerHTML, /Preview/);
  assert.ok(sizes.every(([, height]) => height > 0));
});

test("an old empty hint immediately followed by a genuine empty state dismisses the card", async () => {
  const items = [reminder(18, "Water")];
  let active_ids = [18];
  const { cards, emit } = await openReminders(() => ({ items: items.splice(0), active_ids }));
  await emit("sync-reminders", []);
  assert.equal(cards.length, 1);
  active_ids = [];
  await emit("sync-reminders", []);
  assert.equal(cards.length, 0);
});
