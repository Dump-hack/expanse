import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";
import vm from "node:vm";

const html = await readFile(new URL("../reminders.html", import.meta.url), "utf8");
const page = html.match(/<script type="module">([\s\S]*?)<\/script>/)[1].replace(/^\s*import [^\n]+;/gm, "");

// Run the actual reminder page with the same initially hidden window as Tauri.
// No paint frame or entrance animation runs until the native window is shown.
async function openReminders(take, { combine = false, action, playSound, animate } = {}) {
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
      children: [],
      setAttribute(name, value) { this[name] = value; },
      appendChild(el) { this.children.push(el); el.parent = this; },
      querySelector(selector) {
        if (selector === ".done") return this.done ??= {};
        return this.children.find(el => el.className?.split(" ").includes(selector.slice(1)));
      },
      animate: animate ?? (() => ({ finished: new Promise(() => {}) })),
      getAnimations: () => [],
      remove() {
        const list = this.parent?.children ?? cards;
        if (list.includes(this)) list.splice(list.indexOf(this), 1);
      },
    }),
  };
  await vm.runInNewContext(`(async () => { ${page} })()`, {
    document, console, action, playSound, matchMedia: () => ({ matches: false }), requestAnimationFrame() {},
    initI18n() {}, applyTheme() {}, icon: () => "", t: text => text, tr: text => text,
    listen: (name, callback) => listeners.set(name, callback),
    invoke: async (name, args) => {
      if (name === "get_settings") return { wellness: { combine }, sound_enabled: true };
      if (name === "take_reminders") return take();
      if (name === "fit_window") sizes.push([args.width, args.height]);
    },
  });
  return { cards, sizes, emit: (name, value) => listeners.get(name)(value) };
}

const reminder = (id, title) => ({ id: title, title, sticky: true, occurrence_id: id });

test("combined reminders show together and one click completes each occurrence once", async () => {
  const done = [], sounds = [];
  const items = [
    { ...reminder(1, "Blink"), id: "blink", sound: "pluck" },
    { ...reminder(2, "Sit tall"), id: "posture" },
    { ...reminder(3, "Water"), sound: "drop" },
  ];
  const { cards, sizes } = await openReminders(() => ({ items, active_ids: [1, 2, 3] }), {
    combine: true, playSound: sound => sounds.push(sound),
    action: async (name, _, args) => { done.push([name, args.occurrenceId]); return true; },
  });
  assert.equal(cards.length, 1);
  const [header, blink, posture, water] = cards[0].children;
  assert.match(blink.innerHTML, /Blink/);
  assert.match(posture.innerHTML, /Sit tall/);
  assert.match(water.innerHTML, /Water/);
  assert.deepEqual(sounds, ["pluck"]);
  const all = header.querySelector(".done-all");
  await Promise.all([all.onclick(), all.onclick()]);
  assert.deepEqual(done, [1, 2, 3].map(id => ["reminder_done", id]));
  assert.equal(cards.length, 0);
  assert.deepEqual(sizes.at(-1), [0, 0]);
});

test("a later arrival joins the open bubble and stays out of a previous bulk click", async () => {
  const done = [];
  let items = [reminder(1, "Water")];
  let active_ids = [1];
  let acknowledge;
  const { cards, emit } = await openReminders(() => ({ items: items.splice(0), active_ids }), {
    combine: true,
    action: (_, __, { occurrenceId }) => {
      done.push(occurrenceId);
      return occurrenceId === 1 ? new Promise(resolve => { acknowledge = resolve; }) : true;
    },
  });
  assert.match(cards[0].innerHTML, /Water/);
  items.push(reminder(2, "Stretch"));
  active_ids.push(2);
  await emit("reminders-updated");
  const [group] = cards;
  assert.equal(group.children.length, 3);
  const completing = group.children[0].querySelector(".done-all").onclick();
  items.push(reminder(3, "Walk"));
  active_ids = [1, 3]; // Another device already completed Stretch.
  await emit("sync-reminders", active_ids);
  acknowledge(true);
  await completing;
  assert.deepEqual(done, [1]);
  assert.equal(cards[0], group);
  assert.equal(group.children.length, 2);
  assert.match(group.children[1].innerHTML, /Walk/);
  await group.children[1].querySelector(".done").onclick();
  assert.deepEqual(done, [1, 3]);
  assert.equal(cards.length, 0);
});

test("dismissing one row does not credit it, and a failed completion can be retried", async () => {
  const requests = [];
  const { cards } = await openReminders(() => ({
    items: [reminder(4, "Water"), reminder(5, "Walk")], active_ids: [4, 5],
  }), {
    combine: true,
    action: async (name, _, { occurrenceId }) => {
      requests.push([name, occurrenceId]);
      return requests.length !== 2;
    },
  });
  const [, water, walk] = cards[0].children;
  await water.querySelector(".sync-dismiss").onclick({ stopPropagation() {} });
  const button = walk.querySelector(".done");
  await button.onclick();
  assert.equal(button.disabled, false);
  assert.equal(cards[0].children[1], walk);
  await button.onclick();
  assert.deepEqual(requests, [["reminder_dismiss", 4], ["reminder_done", 5], ["reminder_done", 5]]);
  assert.equal(cards.length, 0);
});

test("a completed card fading out cannot reappear as a disabled row", async () => {
  const items = [reminder(null, "Water")];
  let entering = true;
  const { cards, emit } = await openReminders(() => ({ items: items.splice(0), active_ids: [] }), {
    combine: true, action: async () => true,
    animate: () => ({ finished: entering ? Promise.resolve() : new Promise(() => {}) }),
  });
  entering = false;
  await cards[0].querySelector(".done").onclick();
  items.push(reminder(null, "Stretch"));
  await emit("reminders-updated");
  assert.equal(cards.length, 1);
  assert.match(cards[0].innerHTML, /Stretch/);
});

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

test("completing a synced reminder skips pending feedback but still reports errors", async () => {
  const api = await readFile(new URL("./api.js", import.meta.url), "utf8");
  let feedback;
  let settle;
  const action = vm.runInNewContext(api.replace(/^import .*;$/m, "").replace(/^export /gm, "") + "\naction", {
    window: { __TAURI__: { core: { invoke(cmd, args) {
      assert.equal(cmd, "action");
      assert.equal(args.occurrenceId, 18);
      return new Promise((resolve, reject) => { settle = { resolve, reject }; });
    } } } },
    document: {
      getElementById: () => feedback,
      createElement: () => ({ setAttribute() {} }),
      body: { append(el) { feedback = el; } },
    },
    t: text => text, tr: text => text, setTimeout() {}, clearTimeout() {},
  });
  const complete = () => action("reminder_done", null, { occurrenceId: 18 });
  const pending = complete();
  assert.equal(feedback, undefined);
  settle.resolve();
  assert.equal(await pending, true);

  // The host may retire the occurrence between showing it and the click.
  const expired = complete();
  settle.reject("State updated");
  assert.equal(await expired, true, "release the widget instead of waiting for a second click");
  assert.equal(feedback, undefined);

  const failed = complete();
  settle.reject("Sync failed");
  assert.equal(await failed, false);
  assert.equal(feedback.textContent, "Sync failed");

  const dismiss = action("reminder_dismiss", null, { occurrenceId: 18 });
  assert.equal(feedback.textContent, "Processing…");
  settle.resolve();
  assert.equal(await dismiss, true);
  assert.equal(feedback.hidden, true);

  const staleDismiss = action("reminder_dismiss", null, { occurrenceId: 18 });
  settle.reject("State updated");
  assert.equal(await staleDismiss, true);
  assert.equal(feedback.textContent, "");
  assert.equal(feedback.hidden, true);
});
