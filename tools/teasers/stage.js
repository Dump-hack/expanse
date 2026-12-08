// Teaser stage: fake desktop + real Expanse pages in iframes, driven by a scripted timeline.
const W = 1600, H = 1000;
const scene = new URLSearchParams(location.search).get("scene") || "hero";
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const days7 = [true, true, true, true, true, false, false];
// the app's real version (served by serve.mjs) for the settings sidebar
const APP_VERSION = (() => {
  try {
    const x = new XMLHttpRequest();
    x.open("GET", "/version", false);
    x.send();
    return x.status === 200 ? x.responseText.trim() : "";
  } catch {
    return "";
  }
})();

const settings = {
  mode: "balanced", work_mins: 20, break_secs: 20, long_enabled: false, long_mins: 5, long_every: 3,
  skip_difficulty: "balanced", wait_while_typing: true, allow_end_early: true, lock_on_break: false,
  prebreak_enabled: true, prebreak_secs: 60, prebreak_visible_secs: 10, prebreak_style: "cursor",
  evening: { enabled: true, from: "21:00", to: "07:00", transition_mins: 30, temperature: 3400, dim: 10 },
  messages: [
    "Look at something at least 20 feet away.",
    "Let your eyes go soft. Breathe out slowly.",
    "Roll your shoulders back a few times.",
    "Stand up and stretch — your back will thank you.",
    "Sip some water.",
  ],
  break_style: "fullscreen", background: "blur", gradient: "dusk", has_image: false, break_css: "", texture: "linen",
  sound_enabled: true, sound: "chime", volume: 0.6, idle_reset_mins: 5,
  smart: { enabled: true, meetings: true, fullscreen: true, fullscreen_action: "wait", apps: ["obs64", "POWERPNT"], cooldown_secs: 60, max_hold_mins: 60, dnd: false, screen_share: false },
  office_hours: { enabled: true, days: days7.slice(), start: "09:00", end: "18:00" },
  planned: [{ id: "lunch", enabled: true, title: "Lunch", icon: "restaurant", time: "12:30", duration_mins: 30, days: days7.slice() }],
  wellness: {
    posture: { id: "posture", enabled: true, title: "Sit tall", body: "Shoulders back, feet flat, screen at eye level.", icon: "accessibility_new", interval_mins: 30, size: "medium", sound: "soft", sticky: false },
    blink: { id: "blink", enabled: true, title: "Blink slowly", body: "Close your eyes for a moment and blink a few times.", icon: "visibility", interval_mins: 15, size: "small", sound: "none", sticky: false },
    custom: [{ id: "c_water", enabled: true, title: "Drink water", body: "", icon: "water_drop", interval_mins: 45, size: "medium", sound: "drop", sticky: false }],
    combine: true, reset_after_break: false, ripple: true,
  },
  focus: { work_mins: 25, break_mins: 5, long_break_mins: 15, long_every: 4, merge_window_mins: 3 },
  shortcuts: { take_break: "", toggle_pause: "", skip_break: "", toggle_focus: "" },
  hooks: { on_break_start: "", on_break_end: "" },
  exercises: false, exercises_short: false,
  launch_at_login: true, theme: "system", onboarded: true, language: "en", check_updates: true, tray_countdown: true, skipped_update: "",
};
if (scene === "hero") Object.assign(settings, { prebreak_secs: 14, prebreak_visible_secs: 60 });
if (scene === "split") Object.assign(settings, { break_style: "split", texture: "mat_teal" });
if (scene === "gentle") Object.assign(settings, { break_style: "gentle" });
if (scene === "exercises") Object.assign(settings, { exercises: true, long_enabled: true });
if (scene === "setup") Object.assign(settings, { onboarded: false, theme: "light" });
if (scene === "settings" || scene === "popover" || scene === "stats" || scene === "evening") settings.theme = "dark";
if (scene === "settingsLight") settings.theme = "light";
if (scene === "focus") settings.theme = "light";

// A year of plausible demo stats (the last 14 days as before; older days feed the heatmap)
const stats = { days: {} };
(() => {
  let seed = 7;
  const rnd = () => ((seed = (seed * 9301 + 49297) % 233280) / 233280);
  const keyOf = (d) => `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
  for (let i = 13; i >= 0; i--) {
    const d = new Date();
    d.setDate(d.getDate() - i);
    const weekend = d.getDay() === 0 || d.getDay() === 6;
    const screen = Math.round((weekend ? 1.2 : 5.5 + rnd() * 2.5) * 3600);
    const taken = Math.round(screen / 1500 * (0.7 + rnd() * 0.25));
    stats.days[keyOf(d)] = { screen_secs: i === 0 ? 4 * 3600 + 1260 : screen, breaks_taken: i === 0 ? 11 : taken, breaks_skipped: Math.round(rnd() * 3), natural_breaks: Math.round(rnd() * 4), reminders_shown: 20, reminders_done: 12, longest_stretch_secs: 1500 + Math.round(rnd() * 900) };
  }
  // Older history: weekdays mostly good (getting better over the year), quiet weekends, a holiday gap.
  let s2 = 11;
  const r2 = () => ((s2 = (s2 * 9301 + 49297) % 233280) / 233280);
  for (let i = 370; i >= 14; i--) {
    const d = new Date();
    d.setDate(d.getDate() - i);
    if (i > 140 && i < 152) continue; // a summer holiday
    const weekend = d.getDay() === 0 || d.getDay() === 6;
    if (weekend && r2() < 0.7) continue;
    const screen = Math.round((weekend ? 1 + r2() : 5 + r2() * 3) * 3600);
    const due = Math.floor(screen / 1200);
    const rate = Math.min(1, 0.45 + (1 - i / 370) * 0.4 + r2() * 0.3);
    const done = Math.round(due * rate);
    const natural = Math.min(done, Math.round(r2() * 2));
    stats.days[keyOf(d)] = { screen_secs: screen, breaks_taken: done - natural, breaks_skipped: Math.max(0, due - done - Math.round(r2() * 2)), natural_breaks: natural, reminders_shown: 18, reminders_done: 10, longest_stretch_secs: 1500 + Math.round(r2() * 1500) };
  }
})();

const MESSAGE = settings.messages[0];
const snapWorking = (next) => ({
  phase: "working", label: next > 0 ? `Next break in ${Math.floor(next / 60)}:${String(next % 60).padStart(2, "0")}` : "Break starting soon",
  work_secs: Math.max(0, 1200 - next), interval_secs: 1200, next_break_in: next, next_is_long: false, prebreak_secs: settings.prebreak_secs,
  paused_until: null, reason: null, break: null, can_skip: true, skip_in: 0, can_end: false, skip_difficulty: settings.skip_difficulty,
});
const snapBreak = (el, kind = "short", total = 20) => ({
  ...snapWorking(0), phase: "break", label: "On a break",
  break: { kind, title: "Time for a break", icon: "", message: MESSAGE, total_secs: total, elapsed_secs: el },
  can_skip: el >= 5, skip_in: Math.max(0, 5 - el), can_end: el >= total - 6,
});

let state = snapWorking(872);
const listeners = [];
const queue = [];
const overlays = document.getElementById("overlays");
const cursorEl = document.getElementById("cursor");
let cursor = { x: 700, y: 520 };

const TEASER = (window.TEASER = {
  settings, shot: null, css: null, done: false,
  on(ev, cb, win) { listeners.push({ ev, cb, win }); },
  emit(ev, payload) {
    for (const l of listeners.slice()) {
      if (l.ev !== ev) continue;
      if (!l.win.frameElement) { listeners.splice(listeners.indexOf(l), 1); continue; }
      try { l.cb({ payload }); } catch (e) { console.warn(e); }
    }
  },
  invoke(cmd, args, win) {
    switch (cmd) {
      case "get_settings": return JSON.parse(JSON.stringify(settings));
      case "get_state": return state;
      case "get_stats": return stats;
      case "get_screenshot": return TEASER.shot;
      case "get_background": return null;
      case "get_break_css": return settings.break_css ? TEASER.css : null;
      case "save_break_css": TEASER.css = args.css; return (settings.break_css = args.name || "theme.css");
      case "clear_break_css": TEASER.css = null; settings.break_css = ""; return null;
      case "take_reminders": return queue.splice(0);
      case "platform_name": return "windows";
      case "app_version": return APP_VERSION;
      case "get_update": return null;
      case "get_evening_status": return { supported: true, reason: "", active: false, strength: 0 };
      case "screen_access": return true;
      case "action": return stageAction(args.name);
      case "fit_window": return fit(win, args);
      default: return null;
    }
  },
  prepShot() { cursorEl.classList.add("hidden"); },
  afterShot() { cursorEl.classList.remove("hidden"); },
  run: () => SCENES[scene]().then(() => (TEASER.done = true)),
});

window.LOG = []; const T0 = performance.now();
function mark(m) { LOG.push(((performance.now() - T0) / 1000).toFixed(2) + " " + m); }
function setState(s) { state = s; mark(s.phase + " " + s.next_break_in + (s.break ? " el" + s.break.elapsed_secs : "")); TEASER.emit("state", s); }

function frameFor(win) { return [...overlays.querySelectorAll("iframe")].find((f) => f.contentWindow === win); }
function fit(win, { width, height }) {
  const f = frameFor(win);
  if (!f) return null;
  if (height <= 0) { f.remove(); return null; }
  f.style.width = width + "px";
  f.style.height = height + "px";
  if (f.dataset.role === "popover") {
    // anchored above the tray icon, like the real window (16px of the frame is shadow room)
    const tray = document.querySelector("#taskbar .yd").getBoundingClientRect();
    f.style.left = Math.round(Math.min(W - width - 4, tray.left + tray.width / 2 - width / 2)) + "px";
    f.style.top = Math.round(tray.top - 8 - height + 8) + "px";
  } else if (f.dataset.role !== "cursor") {
    f.style.left = Math.round((W - width) / 2) + "px";
    f.style.top = "48px";
  }
  return null;
}

function openFrame(role, src, css) {
  const f = document.createElement("iframe");
  f.dataset.role = role;
  f.setAttribute("allowtransparency", "true");
  Object.assign(f.style, css);
  f.src = src;
  overlays.appendChild(f);
  return f;
}

// --------------------------------------------------------------- cursor
function placeCursor() {
  cursorEl.style.transform = `translate(${cursor.x}px, ${cursor.y}px)`;
  const pill = overlays.querySelector('iframe[data-role="cursor"]');
  if (pill) { pill.style.left = cursor.x + 18 + "px"; pill.style.top = cursor.y + 22 + "px"; }
}
function moveCursor(x, y, ms = 700) {
  const from = { ...cursor };
  const t0 = performance.now();
  return new Promise((res) => {
    const step = () => {
      const now = performance.now();
      const p = Math.min(1, (now - t0) / ms);
      const e = p < 0.5 ? 4 * p * p * p : 1 - Math.pow(-2 * p + 2, 3) / 2; // easeInOutCubic
      cursor.x = from.x + (x - from.x) * e;
      cursor.y = from.y + (y - from.y) * e;
      placeCursor();
      p < 1 ? setTimeout(step, 16) : res();
    };
    requestAnimationFrame(step);
  });
}
function clickRipple() {
  const r = document.getElementById("ripple");
  r.style.left = cursor.x + 3 + "px";
  r.style.top = cursor.y + 3 + "px";
  r.animate([{ opacity: 0.9, transform: "scale(.4)" }, { opacity: 0, transform: "scale(1.3)" }], { duration: 450, easing: "ease-out" });
  cursorEl.animate([{ transform: `translate(${cursor.x}px, ${cursor.y}px) scale(1)` }, { transform: `translate(${cursor.x}px, ${cursor.y}px) scale(.86)` }, { transform: `translate(${cursor.x}px, ${cursor.y}px) scale(1)` }], { duration: 220 });
}
/** Moves the fake cursor onto an element inside an iframe and clicks it. */
async function clickIn(frame, selector, ms = 650) {
  const el = frame.contentDocument.querySelector(selector);
  if (!el) { console.warn("missing", selector); return; }
  const fr = frame.getBoundingClientRect();
  const r = el.getBoundingClientRect();
  await moveCursor(fr.left + r.left + Math.min(r.width / 2, 60), fr.top + r.top + r.height / 2, ms);
  await sleep(120);
  clickRipple();
  el.click();
  await sleep(200);
}
placeCursor();

// Focus session as the Rust core would report it (25 min periods, 4 per session).
let focusTicker = null;
function stageAction(name) {
  if (name === "start_focus") {
    let left = 25 * 60 - 12 * 60 - 30; // demo: already 12:30 into the second period
    const push = () => setState({ ...state, focus: { cycle: 2, total: 4, phase: "work", secs_left: left--, long: false } });
    push();
    focusTicker = setInterval(push, 1000);
  } else if (name === "stop_focus") {
    clearInterval(focusTicker);
    setState({ ...state, focus: null });
  }
  return null;
}

// --------------------------------------------------------------- scenes
async function runBreak(stepMs, kind = "short", total = 20, from = 1) {
  setState(snapBreak(from - 1, kind, total));
  const f = openFrame("break", "/app/break.html?primary=1", { left: "0", top: "0", width: W + "px", height: H + "px" });
  await sleep(900);
  for (let el = from; el <= total; el++) {
    await sleep(stepMs);
    setState(snapBreak(el, kind, total));
  }
  setState(snapWorking(1200));
  TEASER.emit("break-ending", 1500);
  await sleep(1550);
  f.remove();
}

const SCENES = {
  async hero() {
    // The default heads-up: a small "Break in 0:14" next to the cursor that follows it,
    // then the last seconds count down ("Starting break in 5…1"), then the desktop blurs.
    await sleep(500);
    let next = 14;
    setState(snapWorking(next));
    openFrame("cursor", "/app/cursor.html", { left: cursor.x + 18 + "px", top: cursor.y + 22 + "px", width: "210px", height: "48px" });
    const wander = moveCursor(760, 470, 3000);
    while (next > 5) {
      await sleep(420);
      setState(snapWorking(--next));
    }
    await wander;
    const drift = moveCursor(980, 600, 2600);
    while (next > 1) {
      await sleep(650);
      setState(snapWorking(--next));
    }
    await sleep(650);
    await drift;
    overlays.querySelectorAll('iframe[data-role="prebreak"], iframe[data-role="cursor"]').forEach((f) => f.remove());
    await runBreak(170);
    await moveCursor(700, 520, 700);
    await sleep(300);
  },

  async reminders() {
    await sleep(400);
    queue.push(settings.wellness.posture);
    openFrame("reminders", "/app/reminders.html", { left: (W - 380) / 2 + "px", top: "48px", width: "380px", height: "120px" });
    await sleep(4300);
    overlays.querySelectorAll('iframe[data-role="reminders"]').forEach((f) => f.remove());
    queue.push(settings.wellness.blink);
    openFrame("reminders", "/app/reminders.html", { left: (W - 380) / 2 + "px", top: "48px", width: "380px", height: "120px" });
    await sleep(4300);
    overlays.querySelectorAll('iframe[data-role="reminders"]').forEach((f) => f.remove());
    await sleep(300);
  },

  async popover() {
    // click the tray icon: the popover opens above it with the live countdown and the score of today
    let next = 872;
    const ticker = setInterval(() => setState(snapWorking(--next)), 1000);
    setState(snapWorking(next));
    await sleep(500);
    const tray = document.querySelector("#taskbar .yd").getBoundingClientRect();
    await moveCursor(tray.left + tray.width / 2 - 4, tray.top + tray.height / 2 - 4, 900);
    await sleep(150);
    clickRipple();
    const f = openFrame("popover", "/app/popover.html", { left: "1300px", top: "600px", width: "332px", height: "420px", colorScheme: "dark" });
    await sleep(2600);
    await clickIn(f, "#pause", 700);
    await sleep(1800);
    // click elsewhere: it closes, like a blur
    await moveCursor(700, 420, 700);
    await sleep(150);
    clickRipple();
    f.remove();
    await sleep(600);
    clearInterval(ticker);
  },

  async gentle() {
    // the screen dims, and the cursor keeps working underneath (clicks pass through)
    await sleep(500);
    const work = (async () => {
      await sleep(1400);
      const spots = [[520, 330], [880, 300], [640, 640], [1060, 560], [760, 420]];
      for (const [x, y] of spots) {
        await moveCursor(x, y, 650);
        await sleep(120);
        clickRipple();
        await sleep(380);
      }
    })();
    await runBreak(230);
    await work;
    await moveCursor(700, 520, 600);
    await sleep(400);
  },

  // A long break with guided exercises on: blink, follow the dot, near and far (3 steps of a 60 s break).
  async exercises() {
    await sleep(500);
    await runBreak(230, "long", 60);
    await sleep(500);
  },

  async setup() {
    const f = settingsFrame;
    await sleep(1400);
    await clickIn(f, "#setupNext", 650);
    await sleep(900);
    await clickIn(f, '#setupModes button[data-v="eye_care"]', 600);
    await sleep(500);
    await clickIn(f, '#setupModes button[data-v="balanced"]', 500);
    await sleep(600);
    await clickIn(f, "#setupNext", 550);
    await sleep(900);
    await clickIn(f, '#setupStyles button[data-v="gentle"]', 600);
    await sleep(700);
    await clickIn(f, '#setupStyles button[data-v="fullscreen"]', 500);
    await sleep(600);
    await clickIn(f, "#setupNext", 600);
    await sleep(1100);
    await moveCursor(700, 520, 600);
    await sleep(400);
  },

  async split() {
    await sleep(500);
    await runBreak(230);
    await sleep(500);
  },

  async settings() {
    const f = settingsFrame;
    let next = 872;
    const ticker = setInterval(() => setState(snapWorking(--next)), 1000);
    await sleep(1200);
    await clickIn(f, '#nav a[data-page="breaks"]', 600);
    await sleep(700);
    await clickIn(f, '#enforce button[data-v="casual"]', 550);
    await sleep(350);
    await clickIn(f, '#enforce button[data-v="balanced"]', 450);
    await sleep(350);
    await clickIn(f, '[data-go="long"]', 550);
    await sleep(550);
    await clickIn(f, '#page-long input[data-bind="long_enabled"]', 500);
    await sleep(700);
    await clickIn(f, "#back", 500);
    await sleep(350);
    await clickIn(f, '#nav a[data-page="screen"]', 550);
    await sleep(650);
    await clickIn(f, '#bgSwatches [data-bg="aurora"]', 500);
    await sleep(550);
    await clickIn(f, '#bgSwatches [data-bg="blur"]', 400);
    await sleep(450);
    await clickIn(f, '#styleCards button[data-v="gentle"]', 500);
    await sleep(600);
    await clickIn(f, '#styleCards button[data-v="fullscreen"]', 450);
    await sleep(450);
    // Wellness: Create new offers presets; add one
    await clickIn(f, '#nav a[data-page="wellness"]', 600);
    await sleep(500);
    f.contentDocument.querySelector("#addReminder").scrollIntoView({ block: "start", behavior: "smooth" });
    await sleep(650);
    await clickIn(f, "#addReminder", 550);
    await sleep(900); // the menu opens and scrolls into view
    await clickIn(f, ".preset-pop button:nth-child(2)", 600);
    await sleep(900);
    await clickIn(f, '#nav a[data-page="today"]', 600);
    await moveCursor(700, 520, 650);
    await sleep(500);
    clearInterval(ticker);
  },

  // Today page: start a focus session, then show the Focus page with the lengths.
  async focus() {
    const f = settingsFrame;
    await sleep(900);
    await clickIn(f, "#homeFocus", 800);
    await sleep(1200);
    await clickIn(f, '#nav a[data-page="focus"]', 700);
    await sleep(1800);
    await clickIn(f, '#nav a[data-page="today"]', 700);
    await moveCursor(900, 560, 600);
    await sleep(1200);
  },

  // Stats page: the weekly summary and streaks, then scroll down to the year heatmap and exports.
  async stats() {
    const f = settingsFrame;
    await sleep(900);
    await clickIn(f, '#nav a[data-page="stats"]', 700);
    await sleep(1800);
    const sc = f.contentDocument.querySelector("#page-stats")?.closest(".scroll") || f.contentDocument.querySelector(".content .scroll");
    const target = f.contentDocument.querySelector("#heat");
    if (sc && target) {
      const to = target.getBoundingClientRect().top - sc.getBoundingClientRect().top + sc.scrollTop - 120;
      const from = sc.scrollTop;
      for (let t = 1; t <= 40; t++) {
        sc.scrollTop = from + (to - from) * (1 - Math.pow(1 - t / 40, 3));
        await sleep(30);
      }
      await sleep(600);
      const cells = target.querySelectorAll("[title], [aria-label]");
      const cell = cells[cells.length - 3];
      const fr = f.getBoundingClientRect();
      if (cell) {
        const r = cell.getBoundingClientRect();
        await moveCursor(fr.left + r.left + r.width / 2, fr.top + r.top + r.height / 2, 900);
      }
      await sleep(1400);
      // point at the export buttons (no click: it would start a download)
      const btn = f.contentDocument.querySelector("#exportCsv");
      if (btn) {
        const r = btn.getBoundingClientRect();
        await moveCursor(fr.left + r.left + r.width / 2, fr.top + r.top + r.height / 2, 800);
      }
    }
    await sleep(1500);
  },

  // Evening filter: open its page, warm the slider, and the whole screen warms and dims
  // (the real filter changes the display's colours; here a warm multiply layer stands in).
  async evening() {
    const f = settingsFrame;
    const warm = document.createElement("div");
    warm.style.cssText = "position:fixed;inset:0;pointer-events:none;z-index:9;mix-blend-mode:multiply;opacity:0;background:rgb(255,196,140)";
    const dim = document.createElement("div");
    dim.style.cssText = "position:fixed;inset:0;pointer-events:none;z-index:9;opacity:0;background:#000";
    document.body.append(warm, dim);
    await sleep(900);
    await clickIn(f, '#nav a[data-page="evening"]', 700);
    await sleep(1200);
    // drag the colour temperature slider from neutral to warm
    const d = f.contentDocument;
    const slider = d.querySelector('#page-evening input[data-bind="evening.temperature"]');
    if (slider) {
      const fr = f.getBoundingClientRect();
      const r = slider.getBoundingClientRect();
      const at = (v) => fr.left + r.left + ((v - 2700) / (6500 - 2700)) * r.width;
      slider.value = 6500; slider.dispatchEvent(new Event("input", { bubbles: true }));
      await moveCursor(at(6500), fr.top + r.top + r.height / 2, 700);
      await sleep(150);
      for (let v = 6500; v >= 3400; v -= 100) {
        slider.value = v;
        slider.dispatchEvent(new Event("input", { bubbles: true }));
        cursor.x = at(v); placeCursor();
        const k = (6500 - v) / (6500 - 3400);
        warm.style.opacity = String(0.9 * k);
        dim.style.opacity = String(0.1 * k);
        await sleep(45);
      }
    }
    await sleep(900);
    await moveCursor(1080, 640, 900);
    await sleep(1600);
  },

  async settingsLight() {
    const f = settingsFrame;
    cursorEl.classList.add("hidden");
    await sleep(300);
    f.contentDocument.querySelector('#nav a[data-page="breaks"]').click();
    await sleep(700);
  },
};

// Settings scenes: open the window before recording so frame 0 is fully rendered.
let settingsFrame = null;
if (scene === "settings" || scene === "settingsLight" || scene === "setup" || scene === "focus" || scene === "stats" || scene === "evening") {
  if (scene !== "settingsLight") document.body.classList.add("dim");
  settingsFrame = openFrame("settings", "/app/index.html", { left: "310px", top: "130px", width: "980px", height: "690px" });
  settingsFrame.classList.add("settings");
}
window.STAGE_READY = true;
