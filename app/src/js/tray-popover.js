import { applyTheme, invoke, listen, requestAction } from "./api.js";
import { initI18n, resolveLanguage, t, tr } from "./i18n.js";
import { icon } from "./icons.js";
import { dayKey, reportDate } from "./stats-logic.js";
import { createTrayCurrent } from "./tray-current.js";
import { createTrayStats, scoreForDay } from "./tray-stats.js";

const card = document.querySelector("#card");
const header = card.querySelector(".tray-header");
const tabs = card.querySelector(".tray-tabs");
const currentTab = card.querySelector("#tray-current-tab");
const statsTab = card.querySelector("#tray-stats-tab");
const currentPanel = card.querySelector("#tray-current");
const statsPanel = card.querySelector("#tray-stats");
const calendarButton = card.querySelector("#tray-calendar");
const settingsButton = card.querySelector("#tray-settings");
const syncStatus = card.querySelector("#tray-sync-status");
const feedback = card.querySelector("#tray-feedback");
const reducedMotion = matchMedia("(prefers-reduced-motion: reduce)");
const reducedTransparency = matchMedia("(prefers-reduced-transparency: reduce)");
const systemDark = matchMedia("(prefers-color-scheme: dark)");
const shadowInset = 16;
const horizontalMargin = 2 * shadowInset;
const backIcon = '<svg class="ms" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M19 12H5l6-6m-6 6 6 6"/></svg>';

let layout = { max_width: 404, max_height: 696, above: false, anchor_x: 50 };
let layoutReady = false;
let snapshot;
let stateSequence = 0;
let stateRequest = 0;
let localeSetting;
let settings;
let settingsTask = Promise.resolve();
let localeTask = Promise.resolve();
let activeView = "current";
let fitFrame = 0;
let fitting = false;
let lastSize = "";
let dismissed = false;
let backdropReady = false;
let backdropWanted = false;
let backdropTask = Promise.resolve();
let capturedBackdrop;
let noticeTimer = 0;
let noticeOwner;

let reportSource;
let report = null;
let reportInFlight = null;
let reportError = false;
let reportRetry = 0;
const requests = new Set();
let actionTarget;
let previousActionTarget;
let latestAction;

const current = createTrayCurrent(currentPanel, { onAction: submit, onEmergencyExit: emergencyExit, onLayout: scheduleFit });
const stats = createTrayStats(statsPanel, {
  onLayout: () => {
    if (!stats.transitioning && document.documentElement.dataset.trayTransitionTheme) {
      delete document.documentElement.dataset.trayTransitionTheme;
      updateBackdrop();
    }
    scheduleFit();
  },
  onCalendarChange: renderCalendarButton,
  onTransitionStart: () => {
    // View transitions keep screenshots of both views. Keep the palette stable until both are gone.
    const scheme = getComputedStyle(card).colorScheme;
    if (scheme === "light" || scheme === "dark") document.documentElement.dataset.trayTransitionTheme = scheme;
  },
});

settingsButton.innerHTML = icon("settings", 25);
systemDark.addEventListener("change", updateBackdrop);
reducedTransparency.addEventListener("change", updateBackdrop);

function renderCalendarButton() {
  calendarButton.hidden = activeView !== "stats";
  const open = stats.calendarOpen;
  const label = t(open ? "Back to statistics" : "Open calendar");
  if (calendarButton.dataset.iconState !== String(open)) {
    calendarButton.innerHTML = open ? backIcon : icon("calendar_month", 22);
    calendarButton.dataset.iconState = String(open);
  }
  calendarButton.setAttribute("aria-label", label);
  calendarButton.setAttribute("aria-expanded", String(open));
  calendarButton.setAttribute("aria-controls", "tray-stats");
  calendarButton.title = label;
  calendarButton.disabled = !open && !stats.canOpenCalendar;
}

function renderHeader() {
  tabs.setAttribute("aria-label", t("Tray card views"));
  currentTab.textContent = t("Current");
  statsTab.textContent = t("Statistics");
  settingsButton.setAttribute("aria-label", t("Open tray menu"));
  settingsButton.title = t("Open tray menu");
}

function timerScope(sync) {
  if (!sync) return "";
  if (sync.connection === "temporary_standalone") return t("Offline · Local timer");
  if (sync.connection === "listening") return t("Waiting for a client");
  if (sync.connection !== "connected") return t("Shared timer reconnecting");
  const online = sync.devices;
  const total = sync.total_devices || online;
  return t("Shared timer · {n}/{total} devices online", { n: online, total });
}

function refreshSettings() {
  settingsTask = settingsTask.then(async () => {
    const previous = settings;
    settings = await invoke("get_settings");
    applyTheme(settings.theme);
    updateBackdrop();
    if (!previous || previous.language !== settings.language) refreshLocale();
    if (previous?.work_mins !== settings.work_mins) render();
  }).catch((error) => console.warn("Could not read tray settings", error));
  return settingsTask;
}

function refreshLocale() {
  localeTask = localeTask.then(async () => {
    const language = resolveLanguage(settings.language);
    if (localeSetting === language) return;
    await initI18n(language);
    localeSetting = language;
    stats.invalidateLabels();
    renderHeader();
    render();
  }).catch((error) => console.warn("Could not apply tray language", error));
}

function switchTab(view, focus = false) {
  if (view !== activeView) {
    if (view === "stats") {
      current.closePauseMenu({ restoreFocus: false });
      // Measure the timer panel while it is visible, after closing its pause picker.
      statsPanel.style.blockSize = `${currentPanel.offsetHeight}px`;
    } else {
      stats.closeCalendar({ animate: false, restore: false });
    }
    card.dataset.switched = "true";
    card.dataset.view = activeView = view;
    const today = view === "current";
    currentPanel.hidden = !today;
    statsPanel.hidden = today;
    currentTab.setAttribute("aria-selected", String(today));
    statsTab.setAttribute("aria-selected", String(!today));
    render();
    if (!today) refreshReport();
  }
  if (focus) (view === "current" ? currentTab : statsTab).focus();
}

currentTab.addEventListener("click", () => switchTab("current"));
statsTab.addEventListener("click", () => switchTab("stats"));
tabs.addEventListener("keydown", (event) => {
  if (!["ArrowLeft", "ArrowRight", "Home", "End"].includes(event.key)) return;
  event.preventDefault();
  const view = event.key === "Home" ? "current" : event.key === "End" ? "stats" : activeView === "current" ? "stats" : "current";
  switchTab(view, true);
});

calendarButton.addEventListener("click", () => stats.toggleCalendar({ opener: calendarButton }));
settingsButton.addEventListener("click", async () => {
  if (settingsButton.getAttribute("aria-expanded") === "true") return;
  current.closePauseMenu({ restoreFocus: false });
  settingsButton.setAttribute("aria-expanded", "true");
  const bounds = settingsButton.getBoundingClientRect();
  try {
    await invoke("open_tray_menu", { x: bounds.left, y: bounds.bottom + 3 });
  } catch (error) {
    showNotice(tr(String(error)), "error");
  } finally {
    settingsButton.setAttribute("aria-expanded", "false");
  }
});

window.addEventListener("keydown", (event) => {
  if (event.key !== "Escape" || event.defaultPrevented || settingsButton.getAttribute("aria-expanded") === "true") return;
  event.preventDefault();
  if (activeView === "current" && current.closePauseMenu()) return;
  if (activeView === "stats" && stats.closeCalendar()) {
    calendarButton.focus();
    return;
  }
  dismiss(true);
});

function dismiss(animate) {
  if (dismissed) return;
  dismissed = true;
  current.closePauseMenu({ restoreFocus: false });
  const close = () => void invoke("fit_window", { width: 0, height: 0 }).catch(() => {});
  if (!animate || reducedMotion.matches || card.dataset.nativeBackdrop === "true") return close();
  void updateBackdrop().then(() => {
    card.dataset.open = "exit";
    setTimeout(close, 280);
  });
}

function updateBackdrop() {
  const enabled = backdropReady && !dismissed && !reducedTransparency.matches &&
    card.dataset.reduceTransparency !== "true" &&
    getComputedStyle(card).colorScheme === "dark";
  if (enabled === backdropWanted) return backdropTask;
  backdropWanted = enabled;
  if (!enabled) {
    delete card.dataset.nativeBackdrop;
    delete card.dataset.capturedBackdrop;
  }
  backdropTask = backdropTask.then(async () => {
    if (enabled !== backdropWanted) return;
    if (layout.capture_backdrop) {
      if (!enabled) return;
      capturedBackdrop ??= await invoke("get_tray_backdrop");
      if (capturedBackdrop && backdropWanted) {
        card.style.setProperty("--tray-backdrop-image", `url("${capturedBackdrop.image}")`);
        card.style.setProperty("--tray-backdrop-height", `${capturedBackdrop.height}px`);
        card.dataset.capturedBackdrop = "true";
      }
      return;
    }
    const applied = await invoke("set_tray_backdrop", { enabled });
    if (enabled && applied && backdropWanted) card.dataset.nativeBackdrop = "true";
  }).catch((error) => console.warn("Could not prepare tray backdrop", error));
  return backdropTask;
}

function setNativeTransparency(reduce) {
  card.dataset.reduceTransparency = String(reduce);
  updateBackdrop();
}

function scheduleFit() {
  if (!fitFrame && !dismissed && layoutReady) fitFrame = requestAnimationFrame(fit);
}

async function fit() {
  cancelAnimationFrame(fitFrame);
  fitFrame = 0;
  if (fitting || dismissed || (activeView === "stats" && stats.transitioning)) return;
  const verticalMargin = layout.flush_top ? shadowInset : 2 * shadowInset;
  const maxHeight = Math.max(1, layout.max_height - verticalMargin - header.offsetHeight - 2);
  card.style.setProperty("--tray-panel-max", `${maxHeight}px`);
  if (activeView === "current") current.fit({ maxHeight });
  const width = card.offsetWidth + horizontalMargin;
  const height = card.offsetHeight + verticalMargin;
  const size = `${width}x${height}`;
  if (lastSize === size) return;
  fitting = true;
  const firstFit = !lastSize;
  lastSize = size;
  const nativeBackdrop = card.dataset.nativeBackdrop === "true";
  if (firstFit && nativeBackdrop) card.dataset.open = "ready";
  try {
    await invoke("fit_window", { width, height });
  } catch (error) {
    console.warn("Could not size tray card", error);
  } finally {
    if (firstFit && !nativeBackdrop && !dismissed) card.dataset.open = "enter";
    fitting = false;
    scheduleFit();
  }
}

function render() {
  const scope = timerScope(snapshot?.sync);
  if (syncStatus.textContent !== scope) syncStatus.textContent = scope;

  const within = [...requests].filter((request) => request.target === actionTarget);
  const pending = new Set(within.map((request) => request.name));
  const workMins = report?.work_mins ?? settings?.work_mins;
  let summary = null;
  if (report) {
    const today = report.days[dayKey(reportDate(report))];
    summary = {
      screenSecs: today?.screen_secs ?? 0,
      breaksTaken: today?.breaks_taken ?? 0,
      score: scoreForDay(today, workMins).score,
    };
  }
  current.render({ snapshot, summary, pending, feedback: null });
  stats.render({ report, workMins, loading: !report && !reportError, stale: !!report && reportError, error: reportError });
  renderCalendarButton();
  scheduleFit();
}

function acceptState(next) {
  if (!next) return;
  const previous = snapshot;
  snapshot = next;
  const context = next.tray?.ready ? next.tray.context : null;
  if ((context || actionTarget) && !sameContext(context, actionTarget?.context)) {
    previousActionTarget = actionTarget;
    actionTarget = context ? { context, extensions: Promise.resolve() } : null;
    showNotice("");
  }
  const source = next.tray?.ready ? next.tray.source : undefined;
  if (source !== reportSource) {
    clearTimeout(reportRetry);
    reportSource = source;
    report = null;
    reportError = false;
    reportInFlight = null;
    showNotice("");
    refreshReport();
  } else if (source && (previous?.tray?.context?.cycle_id !== next.tray.context?.cycle_id
    || (previous?.phase === "break" && next.phase !== "break"))) {
    refreshReport(true);
  }
  render();
}

async function refreshState() {
  const events = stateSequence;
  const request = ++stateRequest;
  try {
    const next = await invoke("get_state");
    if (request === stateRequest && events === stateSequence) acceptState(next);
  } catch (error) {
    console.warn("Could not read tray timer", error);
  }
}

async function refreshReport(replace = false) {
  if (!reportSource || (reportInFlight && !replace) || dismissed) return;
  clearTimeout(reportRetry);
  const batch = { source: reportSource };
  reportInFlight = batch;
  try {
    const next = await invoke("get_stats", { tray: true });
    if (reportInFlight !== batch) return;
    if (next?.source !== batch.source || !next.days) {
      // A source may switch on the backend before its state event reaches this window.
      void refreshState();
      reportRetry = setTimeout(refreshReport, 1000);
      return;
    }
    report = next;
    reportError = false;
  } catch (error) {
    if (reportInFlight !== batch) return;
    reportError = true;
    console.warn("Could not read tray statistics", error);
  } finally {
    if (reportInFlight === batch) {
      reportInFlight = null;
      render();
    }
  }
}

function showNotice(message, kind = "", duration = 5000, owner) {
  clearTimeout(noticeTimer);
  noticeOwner = owner;
  if (!message) {
    feedback.replaceChildren();
    return;
  }
  const pill = document.createElement("p");
  pill.className = "tray-message";
  pill.dataset.kind = kind;
  if (kind === "success") pill.innerHTML = icon("check", 16);
  pill.append(message);
  feedback.replaceChildren(pill);
  if (duration) noticeTimer = setTimeout(() => feedback.replaceChildren(), duration);
}

const sameContext = (left, right) => left && right &&
  Object.keys(left).every((key) => left[key] === right[key]) &&
  Object.keys(left).length === Object.keys(right).length;

const sameActionAuthority = (left, right) => left && right &&
  left.source === right.source && left.epoch === right.epoch && left.session === right.session;

function submit(name, arg, options = {}) {
  const target = actionTarget;
  if (!target || !snapshot.tray.can_act || dismissed) return;
  const extend = name === "extend_break_countdown";
  if ([...requests].some((request) => request.target === target && (!extend || request.name !== name))) return;
  const request = { name, target };
  requests.add(request);
  render();
  if (extend) {
    target.extensions = target.extensions.then(() => perform(request, arg, options));
  } else {
    void perform(request, arg, options);
  }
}

async function perform(request, arg, options) {
  const { name, target } = request;
  const { context } = target;
  const extend = name === "extend_break_countdown";
  try {
    if (dismissed || target !== actionTarget || !snapshot.tray.can_act) return;
    latestAction = request;
    showNotice(t("Processing…"), "pending", 0, request);
    const acknowledged = await requestAction(name, arg, { ...options, trayContext: context });
    if (dismissed || latestAction !== request || !sameActionAuthority(context, actionTarget?.context)) return;
    await refreshState();
    // An accepted action can advance its own target before its receipt reaches the UI.
    const advanced = target === previousActionTarget && !sameContext(context, acknowledged);
    if (dismissed || latestAction !== request || (target !== actionTarget && !advanced) ||
        !sameContext(acknowledged, actionTarget?.context)) return;
    if (extend) showNotice(t("Delayed by {n} minutes", { n: arg }), "success", 2600);
    else showNotice("");
    if (name === "take_break" || name === "skip") dismiss(false);
  } catch (error) {
    if (dismissed || latestAction !== request || target !== actionTarget) return;
    const message = String(error);
    if (message === "Host confirmation timed out") {
      showNotice(t("Confirmation pending. Refreshing the timer…"), "error");
    } else {
      showNotice(tr(message), "error");
    }
    await refreshState();
  } finally {
    requests.delete(request);
    if (noticeOwner === request) showNotice("");
    render();
  }
}

async function emergencyExit(breakId) {
  const target = actionTarget;
  if (!target || !snapshot.tray.can_emergency_exit || dismissed) return;
  const request = { name: "sync_emergency_exit", target };
  if ([...requests].some((item) => item.name === request.name && item.target === target)) return;
  requests.add(request);
  latestAction = request;
  showNotice(t("Processing…"), "pending", 0, request);
  render();
  try {
    const receipt = await invoke("sync_emergency_exit", { breakId, trayContext: target.context });
    if (dismissed || latestAction !== request || target !== actionTarget) return;
    if (receipt?.peer_unconfirmed) showNotice(t("Local overlay closed. Closure on other devices is unconfirmed."), "success");
    else showNotice(t("Break overlay closed"), "success", 2600);
  } catch (error) {
    if (!dismissed && latestAction === request && target === actionTarget) showNotice(tr(String(error)), "error");
  } finally {
    requests.delete(request);
    if (noticeOwner === request) showNotice("");
    render();
  }
}

async function start() {
  renderHeader();
  const layoutRequest = invoke("popover_layout").catch((error) => {
    console.warn("Could not read tray work area", error);
  });
  // Register the stream before the bootstrap read so a late reply cannot replace a newer event.
  await Promise.all([
    listen("state", (next) => {
      stateSequence++;
      acceptState(next);
    }),
    listen("tray-settings-changed", refreshSettings),
    listen("tray-native-transparency", setNativeTransparency),
    listen("tray-stats-changed", (source) => {
      if (source === reportSource) refreshReport(true);
    }),
    listen("tray-dismiss", () => dismiss(true)),
  ]).catch((error) => console.warn("Could not subscribe to tray events", error));
  const [initialLayout] = await Promise.all([layoutRequest, refreshSettings(), refreshState()]);
  layout = initialLayout ?? layout;
  card.toggleAttribute("data-capture-backdrop", layout.capture_backdrop === true);
  if (card.dataset.reduceTransparency === undefined) {
    setNativeTransparency(layout.reduce_transparency === true);
  }
  card.style.setProperty("--tray-width", `${Math.max(1, layout.max_width - horizontalMargin)}px`);
  card.style.setProperty("--anchor-x", `${layout.anchor_x}%`);
  card.dataset.anchor = layout.above ? "above" : "below";
  card.toggleAttribute("data-flush-top", layout.flush_top === true);
  // Show the native material and its content together on the first frame.
  backdropReady = true;
  await updateBackdrop();
  if (dismissed) return;
  layoutReady = true;
  new ResizeObserver(scheduleFit).observe(card);
  document.fonts.ready.then(scheduleFit);
  render();
  // A hidden native WebView may not produce an animation frame until fit_window shows it.
  void fit();
  setInterval(refreshReport, 10000);
}

void start();
