import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";
import vm from "node:vm";

const html = await readFile(new URL("../reminders.html", import.meta.url), "utf8");
const page = html.match(/<script type="module">([\s\S]*?)<\/script>/)[1].replace(/^\s*import [^\n]+;/gm, "");

// Run the actual reminder page with the same initially hidden window as Tauri.
// No paint frame or entrance animation runs until the native window is shown.
async function openReminders(take, { combine = false, action, playSound, animate, reduce = false, setTimeout } = {}) {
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
      parts: new Map(),
      get classList() {
        return { add: (...names) => { this.className = [...new Set([...this.className.split(" "), ...names])].join(" "); } };
      },
      setAttribute(name, value) { this[name] = value; },
      appendChild(el) { this.children.push(el); el.parent = this; },
      querySelector(selector) {
        if ([".tube", ".orb", ".shaft", ".chev", ".eye1", ".eye2"].includes(selector)) {
          if (!this.parts.has(selector)) this.parts.set(selector, { owner: this, animate: this.animate });
          return this.parts.get(selector);
        }
        return this.children.find(el => el.className?.split(" ").includes(selector.slice(1)));
      },
      querySelectorAll(selector) {
        assert.equal(selector, ".eye");
        return [this.querySelector(".eye1"), this.querySelector(".eye2")];
      },
      animate: animate ?? (() => ({ finished: Promise.resolve() })),
      getAnimations() { return [this, ...this.parts.values()].map(el => el.animation).filter(Boolean); },
      remove() {
        const list = this.parent?.children ?? cards;
        if (list.includes(this)) list.splice(list.indexOf(this), 1);
      },
    }),
  };
  await vm.runInNewContext(`(async () => { ${page} })()`, {
    document, console, action, playSound, setTimeout, matchMedia: () => ({ matches: reduce }), requestAnimationFrame() {},
    initI18n() {}, applyTheme() {}, icon: () => "", t: text => text, tr: text => text,
    listen: (name, callback) => listeners.set(name, callback),
    invoke: async (name, args) => {
      if (name === "get_settings") return { wellness: { combine }, sound_enabled: true };
      if (name === "take_reminders") return take();
      if (name === "fit_window") sizes.push([args.width, args.height]);
    },
  });
  const visible = () => {
    const shown = cards.filter(el => !el.hidden);
    assert.equal(shown.length, 1, "exactly one animation or bubble should be visible");
    return shown[0];
  };
  return { cards, sizes, visible, emit: (name, value) => listeners.get(name)(value) };
}

const reminder = (id, title) => ({ id: title, title, sticky: true, occurrence_id: id });
const flush = () => new Promise(resolve => setImmediate(resolve));

function stepAnimations() {
  const steps = [];
  return {
    steps,
    animate(frames, options) {
      let resolve, reject;
      const finished = new Promise((yes, no) => { resolve = yes; reject = no; });
      const step = { el: this.owner ?? this, resolve, frames, options };
      const animation = { finished, cancel: () => {
        if (steps.includes(step)) steps.splice(steps.indexOf(step), 1);
        reject(new DOMException("Cancelled", "AbortError"));
      } };
      this.animation = animation;
      steps.push(step);
      return animation;
    },
    async custom(el, pin = false) {
      for (const duration of pin ? [520, 2000] : [520, 2000, 380]) await this.finish(el, duration);
    },
    async finish(el, duration) {
      assert.ok(steps.length, "expected an animation");
      for (const step of steps.splice(0)) {
        assert.equal(step.el, el);
        if (duration) assert.equal(step.options.duration, duration);
        step.resolve();
      }
      await flush();
    },
  };
}

test("a later reminder gets the screen to itself before the pending list returns", async () => {
  const clock = stepAnimations();
  const items = [reminder(1, "Water"), reminder(2, "Stretch")];
  const active_ids = [1, 2];
  const actions = [];
  const { visible, sizes, emit } = await openReminders(() => ({ items: items.splice(0), active_ids }), {
    combine: true, animate: clock.animate,
    action: async (_, __, { occurrenceId }) => { actions.push(occurrenceId); return true; },
  });
  assert.match(visible().innerHTML, /Water/);
  await clock.custom(visible());
  assert.match(visible().innerHTML, /Stretch/);
  await clock.custom(visible());
  const group = visible();
  await clock.finish(group, 260);
  items.push(reminder(3, "Walk"));
  active_ids.push(3);
  await emit("reminders-updated");
  assert.equal(group.children.length, 3, "no new row during the fade-out");
  assert.equal(group.inert, true);
  assert.equal(visible(), group);
  await clock.finish(group, 180);
  const preview = visible();
  assert.notEqual(preview, group);
  assert.match(preview.innerHTML, /Walk/);
  assert.equal(preview.querySelector(".done"), undefined);
  assert.equal(group.hidden, true);
  await clock.custom(preview);
  await clock.finish(group, 260);
  assert.equal(visible(), group);
  assert.equal(group.inert, false);
  assert.equal(group.children.length, 4);
  assert.deepEqual(actions, []);
  assert.ok(sizes.every(([, height]) => height > 0));
  await group.children[0].querySelector(".done-all").onclick();
  assert.deepEqual(actions, [1, 2, 3]);
  assert.deepEqual(sizes.at(-1), [0, 0]);
});

test("simultaneous arrivals play the full blink, posture and card animations before the first bubble", async () => {
  const clock = stepAnimations();
  const done = [], sounds = [];
  const items = [
    { ...reminder(1, "Blink"), id: "blink", sound: "pluck" },
    { ...reminder(2, "Sit tall"), id: "posture" },
    { ...reminder(3, "Water"), sound: "drop" },
  ];
  const { cards, sizes, visible } = await openReminders(() => ({ items, active_ids: [1, 2, 3] }), {
    combine: true, animate: clock.animate, playSound: sound => sounds.push(sound),
    action: async (name, _, args) => { done.push([name, args.occurrenceId]); return true; },
  });
  assert.deepEqual(sizes, [[320, 100]]);
  assert.equal(visible().className, "stage blink");
  assert.doesNotMatch(visible().innerHTML, /done-pill/);
  for (const duration of [1000, 1900, 200, 800]) await clock.finish(visible(), duration);
  assert.equal(visible().className, "stage posture");
  for (const duration of [1900, 1100, 800]) await clock.finish(visible(), duration);
  assert.match(visible().innerHTML, /Water/);
  await clock.custom(visible());
  assert.match(visible().className, /\bgroup\b/);
  await clock.finish(visible(), 260);
  assert.deepEqual(done, []);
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

test("the glass summary keeps the row action and exposes a close button only for shared reminders", async () => {
  for (const shared of [false, true]) {
    const items = [
      reminder(shared ? 1 : null, "Blink"),
      { ...reminder(shared ? 2 : null, "Water"), sticky: false },
    ];
    const { visible } = await openReminders(() => ({ items, active_ids: shared ? [1, 2] : [] }), {
      combine: true, setTimeout() {}, action: assert.fail,
    });
    await flush();
    const group = visible();
    assert.match(group.className, /\bnotice-card\b/);
    const [header, sticky, transient] = group.children;
    assert.match(header.querySelector(".done-all").className, /\bmain\b/);
    assert.match(sticky.querySelector(".done").innerHTML, /Done/);
    assert.equal(transient.querySelector(".done").innerHTML, "OK");
    for (const row of [sticky, transient]) {
      assert.doesNotMatch(row.className, /\bnotice-card\b/, "rows share the summary's surface");
      const close = row.querySelector(".sync-dismiss");
      assert.equal(!!close, shared);
      if (shared) assert.equal(close["aria-label"], "Dismiss reminder");
    }
  }
});

test("a later arrival joins the open bubble and stays out of a previous bulk click", async () => {
  const done = [];
  let items = [reminder(1, "Water")];
  let active_ids = [1];
  let acknowledge;
  const { cards, emit } = await openReminders(() => ({ items: items.splice(0), active_ids }), {
    combine: true, animate: () => ({ finished: Promise.resolve() }),
    action: (_, __, { occurrenceId }) => {
      done.push(occurrenceId);
      return occurrenceId === 1 ? new Promise(resolve => { acknowledge = resolve; }) : true;
    },
  });
  await flush();
  assert.match(cards[0].innerHTML, /Water/);
  assert.ok(cards[0].querySelector(".done-pill"));
  items.push(reminder(2, "Stretch"));
  active_ids.push(2);
  await emit("reminders-updated");
  await flush();
  const [group] = cards;
  assert.equal(group.children.length, 3);
  assert.equal(group["data-count"], "2");
  const completing = group.children[0].querySelector(".done-all").onclick();
  items.push(reminder(3, "Walk"));
  active_ids = [1, 3]; // Another device already completed Stretch.
  await emit("sync-reminders", active_ids);
  acknowledge(true);
  await completing;
  await flush();
  assert.deepEqual(done, [1]);
  assert.match(cards[0].innerHTML, /Walk/);
  await cards[0].onclick();
  await flush();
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
  await flush();
  const [, water, walk] = cards[0].children;
  assert.equal(cards[0]["data-count"], "2");
  await water.querySelector(".sync-dismiss").onclick({ stopPropagation() {} });
  assert.equal(cards[0]["data-count"], "1");
  const button = walk.querySelector(".done");
  await button.onclick();
  assert.equal(button.disabled, false);
  assert.equal(cards[0]["data-count"], "1");
  assert.equal(cards[0].children[1], walk);
  await button.onclick();
  assert.deepEqual(requests, [["reminder_dismiss", 4], ["reminder_done", 5], ["reminder_done", 5]]);
  assert.equal(cards.length, 0);
});

test("a single sticky reminder keeps its own visual and a Done button in either mode", async () => {
  for (const combine of [false, true]) {
    for (const id of ["blink", "posture", "Water"]) {
      const clock = stepAnimations(), actions = [];
      const r = reminder(id === "Water" ? null : 1, id);
      const { cards, visible, sizes } = await openReminders(() => ({ items: [r], active_ids: [1] }), {
        combine, animate: clock.animate,
        action: async (name, _, args) => { actions.push([name, args.reminderId, args.occurrenceId]); return true; },
      });
      const el = visible();
      assert.equal(el.inert, true);
      assert.equal(el.className.includes("notice-card"), id === "Water");
      assert.equal(el.querySelector(".done-pill"), undefined);
      const durations = id === "blink" ? [1000, 1900, 200] : id === "posture" ? [1900, 1100] : [520, 2000];
      for (const duration of durations) await clock.finish(el, duration);
      assert.equal(visible(), el);
      assert.equal(el.inert, false);
      assert.match(el.className, /still waiting/);
      assert.match(el.querySelector(".done-pill").className, /\bnotice-card\b/);
      assert.match(el.querySelector(".done-pill").innerHTML, /Done/);
      assert.equal(el.querySelector(".sync-dismiss"), undefined);
      assert.equal(el.querySelector(".done"), undefined);
      assert.equal(clock.steps.length, 0);
      await Promise.all([el.onclick(), el.onclick()]);
      await clock.finish(el, 180);
      assert.deepEqual(actions, [["reminder_done", id, r.occurrence_id]]);
      assert.equal(cards.length, 0);
      assert.deepEqual(sizes.at(-1), [0, 0]);
    }
  }
});

test("one transient reminder ends with its animation, with no card, click or timer", async () => {
  for (const combine of [false, true]) {
    for (const id of ["blink", "posture", "Water"]) {
      const clock = stepAnimations();
      const { visible, cards, sizes } = await openReminders(() => ({
        items: [{ ...reminder(6, id), sticky: false }], active_ids: [6],
      }), { combine, animate: clock.animate, action: assert.fail, setTimeout: assert.fail });
      const el = visible();
      assert.ok(!el.querySelector(".sync-dismiss") && !el.querySelector(".done-pill") && !el.querySelector(".done"));
      const durations = id === "blink" ? [1000, 1900, 200, 800] : id === "posture" ? [1900, 1100, 800] : [520, 2000, 380];
      for (const duration of durations) await clock.finish(el, duration);
      assert.equal(cards.length, 0);
      assert.deepEqual(sizes.at(-1), [0, 0]);
    }
  }
});

test("separate reminders play every animation before waiting for individual completions", async () => {
  for (const sticky of [false, true]) {
    const clock = stepAnimations(), done = [];
    const items = ["Water", "Walk", "Stretch"].map((id, i) => ({ ...reminder(i + 1, id), sticky }));
    const { visible, cards, sizes } = await openReminders(() => ({ items, active_ids: [1, 2, 3] }), {
      animate: clock.animate, action: async (_, __, args) => { done.push(args.occurrenceId); return true; },
    });
    for (const r of items) {
      assert.equal(visible().title, r.title);
      assert.equal(visible().inert, true);
      await clock.custom(visible());
    }
    assert.deepEqual(done, []);
    if (sticky) for (const r of items) {
      const el = visible();
      assert.equal(el.title, r.title);
      assert.ok(el.querySelector(".done-pill"));
      assert.equal(el.querySelector(".sync-dismiss"), undefined);
      await clock.finish(el, 260);
      await el.onclick();
      await clock.finish(el, 180);
    }
    assert.deepEqual(done, sticky ? [1, 2, 3] : []);
    assert.equal(cards.length, 0);
    assert.deepEqual(sizes.at(-1), [0, 0]);
  }
});

test("a newcomer preempts a static reminder and never replays an unfinished reminder", async () => {
  for (const combine of [false, true]) {
    const clock = stepAnimations();
    const items = [reminder(null, "Water")];
    const { emit, visible } = await openReminders(() => ({ items: items.splice(0), active_ids: [] }),
      { combine, animate: clock.animate, action: async () => true });
    const original = visible();
    await clock.custom(original, true);
    items.push(reminder(null, "Water"));
    await emit("reminders-updated");
    await flush();
    assert.equal(clock.steps.length, 0);
    items.push({ ...reminder(null, "Walk"), sticky: combine }, reminder(null, "Water"));
    await emit("reminders-updated");
    await clock.finish(original, 180);
    assert.equal(visible().title, "Walk");
    await clock.custom(visible());
    await clock.finish(visible(), 260);
    if (combine) {
      assert.deepEqual(visible().children.slice(1).map(el => el.title), ["Water", "Walk"]);
    } else {
      assert.equal(visible().title, "Water");
      assert.ok(visible().querySelector(".done-pill"));
    }
    assert.equal(clock.steps.length, 0);
  }
});

test("the next delivery uses the new grouping setting without replaying older reminders", async () => {
  const clock = stepAnimations();
  const items = [reminder(null, "Water"), reminder(null, "Tea")];
  let combine = true;
  const { emit, visible } = await openReminders(() => ({ items: items.splice(0), active_ids: [], combine }),
    { animate: clock.animate, action: assert.fail });
  await clock.custom(visible());
  await clock.custom(visible());
  await clock.finish(visible(), 260);
  assert.match(visible().className, /\bgroup\b/);

  combine = false;
  items.push(reminder(null, "Stretch"));
  await emit("reminders-updated");
  await clock.finish(visible(), 180);
  assert.equal(visible().title, "Stretch");
  await clock.custom(visible());
  await clock.finish(visible(), 260);
  assert.equal(visible().title, "Water");
  assert.ok(visible().querySelector(".done-pill"));

  combine = true;
  items.push(reminder(null, "Walk"));
  await emit("reminders-updated");
  await clock.finish(visible(), 180);
  assert.equal(visible().title, "Walk");
  await clock.custom(visible());
  await clock.finish(visible(), 260);
  assert.deepEqual(visible().children.slice(1).map(row => row.title), ["Water", "Tea", "Stretch", "Walk"]);
  assert.equal(clock.steps.length, 0);
});

test("an expired shared single fades out without sending a completion", async () => {
  const clock = stepAnimations();
  const items = [reminder(12, "Water")];
  let active_ids = [12];
  const { cards, sizes, emit, visible } = await openReminders(() => ({ items: items.splice(0), active_ids }),
    { combine: true, animate: clock.animate, action: assert.fail });
  const single = visible();
  await clock.custom(single, true);
  assert.ok(single.querySelector(".done-pill"));
  active_ids = [];
  await emit("sync-reminders", active_ids);
  await clock.finish(single, 180);
  assert.equal(cards.length, 0);
  assert.deepEqual(sizes.at(-1), [0, 0]);
});

test("arrivals during playback join the tail and repeat notifications do not replay any occurrence", async () => {
  const clock = stepAnimations();
  const water = reminder(1, "Water"), walk = reminder(2, "Walk"), stretch = reminder(3, "Stretch");
  const items = [water, walk];
  const active_ids = [1, 2];
  const { visible, emit } = await openReminders(() => ({ items: items.splice(0), active_ids }), {
    combine: true, animate: clock.animate,
  });
  const first = visible();
  items.push(water, walk, stretch, stretch);
  active_ids.push(3);
  await emit("reminders-updated");
  assert.equal(visible(), first);
  for (const r of [water, walk, stretch]) {
    assert.ok(visible().innerHTML.includes(r.title));
    await clock.custom(visible());
  }
  const group = visible();
  await clock.finish(group);
  assert.deepEqual(group.children.slice(1).map(el => el.title), ["Water", "Walk", "Stretch"]);
  items.push(water);
  await emit("reminders-updated");
  assert.equal(visible(), group);
  assert.equal(clock.steps.length, 0);
});

test("remote completion cancels the current animation and skips invalid queued or hidden rows", async () => {
  const clock = stepAnimations();
  const items = [reminder(1, "Water"), reminder(2, "blink"), reminder(3, "Stretch"), reminder(4, "Walk")];
  let active_ids = [1, 2, 3, 4];
  const { visible, emit, sizes, cards } = await openReminders(() => ({ items: items.splice(0), active_ids }), {
    combine: true, animate: clock.animate,
  });
  await clock.custom(visible());
  assert.equal(visible().className, "stage blink");
  await clock.finish(visible(), 1000);
  active_ids = [4];
  await emit("sync-reminders", active_ids);
  await flush();
  assert.match(visible().innerHTML, /Walk/);
  await clock.custom(visible(), true);
  assert.equal(visible().title, "Walk");
  assert.ok(visible().querySelector(".done-pill"));
  assert.ok(sizes.every(([, h]) => h > 0));
  active_ids = [];
  await emit("sync-reminders", active_ids);
  await clock.finish(visible(), 180);
  assert.equal(cards.length, 0);
  assert.deepEqual(sizes.at(-1), [0, 0]);
});

test("retiring the last row during fade-out does not lose the next arrival", async () => {
  const clock = stepAnimations();
  const items = [reminder(1, "Water")];
  let active_ids = [1];
  const { visible, emit, sizes } = await openReminders(() => ({ items: items.splice(0), active_ids }), {
    combine: true, animate: clock.animate,
  });
  await clock.custom(visible(), true);
  active_ids.push(2);
  items.push(reminder(2, "Walk"));
  await emit("reminders-updated");
  active_ids = [2];
  await emit("sync-reminders", active_ids);
  await clock.finish(visible(), 180);
  assert.match(visible().innerHTML, /Walk/);
  await clock.custom(visible(), true);
  assert.equal(visible().title, "Walk");
  assert.ok(visible().querySelector(".done-pill"));
  assert.ok(sizes.every(([, h]) => h > 0));
});

test("reduced motion holds a static card and transient rows only time out after the bubble opens", async () => {
  const clock = stepAnimations();
  const timers = [];
  const { visible } = await openReminders(() => ({
    items: [{ ...reminder(null, "posture"), sticky: false }, reminder(null, "Walk")], active_ids: [],
  }), {
    combine: true, reduce: true, animate: clock.animate,
    setTimeout: (fn, duration) => timers.push({ fn, duration }),
  });
  for (const title of ["posture", "Walk"]) {
    assert.match(visible().className, /still/);
    assert.equal(visible().title, title);
    assert.equal(clock.steps[0].frames.some(frame => "transform" in frame), false);
    assert.equal(timers.length, 0);
    await clock.finish(visible(), 1400);
  }
  await clock.finish(visible(), 1);
  assert.equal(timers.length, 1);
  assert.equal(timers[0].duration, 5000);
  timers[0].fn();
  assert.deepEqual(visible().children.slice(1).map(el => el.title), ["Walk"]);
});

test("a new animation does not reset a transient row's timeout or count auto-close as done", async () => {
  const clock = stepAnimations();
  const timers = [], actions = [];
  const items = [{ ...reminder(null, "Water"), sticky: false }, reminder(null, "Stretch")];
  const { cards, sizes, visible, emit } = await openReminders(() => ({ items: items.splice(0), active_ids: [] }), {
    combine: true, animate: clock.animate,
    setTimeout: (fn, duration) => timers.push({ fn, duration }),
    action: async name => { actions.push(name); return true; },
  });
  await clock.custom(visible());
  await clock.custom(visible());
  await clock.finish(visible(), 260);
  assert.equal(timers[0].duration, 5000);
  items.push({ ...reminder(null, "Walk"), sticky: false, size: "large" });
  await emit("reminders-updated");
  await clock.finish(visible());
  const second = visible();
  timers[0].fn();
  assert.equal(visible(), second);
  await clock.custom(second);
  await clock.finish(visible(), 260);
  assert.deepEqual(visible().children.slice(1).map(el => el.title), ["Stretch", "Walk"]);
  assert.deepEqual(timers.map(t => t.duration), [5000, 5000]);
  timers[1].fn();
  await flush();
  assert.deepEqual(visible().children.slice(1).map(el => el.title), ["Stretch"]);
  await visible().children[1].querySelector(".done").onclick();
  await flush();
  assert.equal(cards.length, 0);
  assert.deepEqual(sizes.at(-1), [0, 0]);
  assert.deepEqual(actions, ["reminder_done"]);
});

test("a full transient summary fades away five seconds after reveal, independent of size", async () => {
  const clock = stepAnimations(), timers = [];
  const items = ["Water", "Tea"].map((id, i) => ({ ...reminder(i + 1, id), sticky: false, size: i ? "large" : "small" }));
  const { visible, cards, sizes } = await openReminders(() => ({ items, active_ids: [1, 2] }), {
    combine: true, animate: clock.animate, action: assert.fail,
    setTimeout: (fn, ms) => timers.push({ fn, ms }),
  });
  for (const r of items) {
    assert.equal(visible().title, r.title);
    await clock.custom(visible());
  }
  assert.equal(timers.length, 0);
  const panel = visible();
  await clock.finish(panel, 260);
  assert.deepEqual(timers.map(t => t.ms), [5000]);
  timers[0].fn();
  await clock.finish(panel, 180);
  assert.equal(cards.length, 0);
  assert.deepEqual(sizes.at(-1), [0, 0]);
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
  await flush();
  assert.match(cards[0].innerHTML, /Water/);
  await emit("sync-reminders", [18, 19]);
  active_ids = [19];
  await emit("sync-reminders", [19]);
  await flush();
  assert.equal(cards.length, 1);
  assert.match(cards[0].innerHTML, /Stretch/);
  active_ids = [];
  await emit("sync-reminders", []);
  await flush();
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
  await flush();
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
