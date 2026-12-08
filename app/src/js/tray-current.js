import { fmtClock } from "./api.js";
import { t } from "./i18n.js";
import { icon } from "./icons.js";

const ADD_MINUTES = [1, 5, 15];
const PAUSE_OPTIONS = [
  ["pause", 30, "For 30 minutes"],
  ["pause", 60, "For 1 hour"],
  ["pause", 120, "For 2 hours"],
  ["pause_tomorrow", null, "Through midnight"],
  ["pause", null, "Until I resume"],
];
const BREAK_NAMES = { short: "Short break", long: "Long break", focus: "Focus break", focus_long: "Long focus break" };
const EMPTY = "—";
const INNER_RADIUS_FRACTION = (93 - 9 / 2) / 200;
const CONTENT_INSET = 6;
const hasTime = (value) => Number.isFinite(value) && value >= 0;
const clock = (secs) => hasTime(secs) ? fmtClock(secs) : EMPTY;
const fraction = (left, total) =>
  hasTime(left) && total > 0 ? Math.min(1, left / total) : 0;

function duration(secs) {
  if (!hasTime(secs)) return EMPTY;
  if (secs < 60) return t("{n}s", { n: Math.floor(secs) });
  const minutes = Math.floor(secs / 60);
  const hours = Math.floor(minutes / 60);
  if (!hours) return t("{n}m", { n: minutes });
  if (minutes % 60 === 0) return t("{n}h", { n: hours });
  return t("{h}h {m}m", { h: hours, m: minutes % 60 });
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

function countdown(snapshot) {
  if (!snapshot?.tray?.ready) {
    return { tone: "neutral", symbol: "hourglass_top", label: t("Reading timer"), value: EMPTY };
  }
  const { phase, next_break_in: next, interval_secs: interval } = snapshot;
  if (phase === "paused") {
    const manual = snapshot.paused_until === -1;
    const left = snapshot.paused_remaining_secs;
    const total = snapshot.pause_total_secs;
    return {
      tone: "pause",
      symbol: "pause",
      label: t("Paused"),
      value: manual ? "" : clock(left),
      detail: t(manual ? "Waiting for manual resume" : "Until automatic resume"),
      progress: manual ? 0 : fraction(left, total),
      note: hasTime(next) ? t("After resuming · Next break in {time}", { time: clock(next) }) : "",
    };
  }
  if (phase === "break" && snapshot.break) {
    const { total_secs: total, elapsed_secs: elapsed } = snapshot.break;
    const left = Math.max(0, total - elapsed);
    return {
      tone: "break",
      symbol: "visibility",
      label: t("of break left"),
      value: clock(left),
      progress: fraction(left, total),
    };
  }
  const due = Number.isFinite(next) && next <= 0;
  if (phase === "away" || phase === "offhours") {
    return {
      tone: "neutral",
      symbol: phase === "away" ? "hourglass_top" : "bedtime",
      label: t(phase === "away" ? "Away" : "Off the clock"),
      value: clock(next),
      note: snapshot.label,
    };
  }
  if (due || snapshot.holding || phase === "smart") {
    return {
      tone: "neutral",
      symbol: "hourglass_top",
      label: t(phase === "smart" && !due ? "Holding breaks" : "break waiting"),
      value: due ? t("Due") : clock(next),
      compact: due,
      note: snapshot.holding ? t("Waiting for a pause in your typing…") : snapshot.label,
    };
  }
  return {
    tone: "work",
    symbol: "hourglass_top",
    label: t("until next break"),
    value: clock(next),
    progress: fraction(next, snapshot.countdown_total_secs ?? interval),
  };
}

export function createTrayCurrent(root, { onAction, onEmergencyExit, onLayout }) {
  root.classList.add("tray-current");
  root.innerHTML = `
    <div class="tray-current-inner" data-no-i18n>
      <div class="tray-current-ring-host">
        <div class="tray-current-ring" data-tone="neutral">
          <svg class="tray-current-ring-svg" viewBox="0 0 200 200" aria-hidden="true">
            <defs>
              <linearGradient id="tray-current-work-gradient" x1="0%" y1="100%" x2="100%" y2="0%">
                <stop offset="0%" style="stop-color:var(--work-ring-start)"/><stop offset="100%" style="stop-color:var(--work-ring-end)"/>
              </linearGradient>
              <linearGradient id="tray-current-break-gradient" x1="0%" x2="100%">
                <stop offset="0%" style="stop-color:var(--break-ring-start)"/><stop offset="100%" style="stop-color:var(--break-ring-end)"/>
              </linearGradient>
              <linearGradient id="tray-current-pause-gradient" x1="0%" x2="100%">
                <stop offset="0%" style="stop-color:var(--score-outer-start)"/><stop offset="100%" style="stop-color:var(--score-outer-end)"/>
              </linearGradient>
            </defs>
            <circle class="tray-current-ring-track" cx="100" cy="100" r="93"/>
            <path class="tray-current-ring-progress" pathLength="100" d="M 100 7 A 93 93 0 1 1 100 193 A 93 93 0 1 1 100 7"/>
          </svg>
          <div class="tray-current-ring-center">
            <div class="tray-current-ring-content" role="timer">
              <span class="tray-current-ring-icon" aria-hidden="true"></span>
              <span class="tray-current-ring-label"></span>
              <strong class="tray-current-ring-value"></strong>
              <span class="tray-current-ring-detail" hidden></span>
            </div>
          </div>
        </div>
      </div>
      <p class="tray-current-ring-note" hidden></p>
      <p class="tray-current-scope" hidden></p>
      <div class="tray-current-primary-actions">
        <button type="button" class="tray-current-primary" data-current-action="take_break"></button>
        ${ADD_MINUTES.map((n) => `<button type="button" class="tray-current-add" data-add-minutes="${n}"></button>`).join("")}
      </div>
      <div class="tray-current-secondary-actions">
        <button type="button" data-current-action="pause" aria-expanded="false" aria-controls="tray-current-pause-options">
          <span data-action-icon></span><span data-action-label></span>
        </button>
        <button type="button" data-current-action="skip">${icon("skip_next", 16)}<span data-action-label></span></button>
        <button type="button" data-current-action="toggle_focus">${icon("timer", 16)}<span data-action-label></span></button>
      </div>
      <div class="tray-current-pause-options" id="tray-current-pause-options" role="group" hidden>
        ${PAUSE_OPTIONS.map((_, i) => `<button type="button" data-pause-option="${i}"></button>`).join("")}
      </div>
      <div class="tray-current-focus" hidden>
        <div class="tray-current-focus-head">
          <span class="tray-current-focus-label"></span><strong class="tray-current-focus-time" role="timer"></strong>
        </div>
        <div class="tray-current-focus-track" aria-hidden="true"><div class="tray-current-focus-progress"></div></div>
      </div>
      <button type="button" class="tray-current-emergency" hidden>${icon("close", 16)}<span data-action-label></span></button>
      <div class="tray-current-info">
        <div class="tray-current-info-row">
          <span class="tray-current-info-icon tray-current-info-icon-work">${icon("bolt", 21)}</span>
          <span data-info-label="work"></span><strong data-info-value="work"></strong>
        </div>
        <div class="tray-current-info-row">
          <span class="tray-current-info-icon tray-current-info-icon-break">${icon("eco", 21)}</span>
          <span data-info-label="next"></span><strong data-info-value="next"></strong>
        </div>
      </div>
      <dl class="tray-current-summary">
        ${["screen", "rested", "score"].map((key) => `
          <div class="tray-current-summary-tile"><dt data-summary-label="${key}"></dt><dd data-summary-value="${key}">${EMPTY}</dd></div>
        `).join("")}
      </dl>
      <span class="tray-current-announcement" role="status"></span>
    </div>
  `;

  const find = (selector) => root.querySelector(selector);
  const inner = find(".tray-current-inner");
  const ringHost = find(".tray-current-ring-host");
  const ring = find(".tray-current-ring");
  const ringProgress = find(".tray-current-ring-progress");
  const ringContent = find(".tray-current-ring-content");
  const ringIcon = find(".tray-current-ring-icon");
  const ringLabel = find(".tray-current-ring-label");
  const ringValue = find(".tray-current-ring-value");
  const ringDetail = find(".tray-current-ring-detail");
  const note = find(".tray-current-ring-note");
  const scope = find(".tray-current-scope");
  const announcement = find(".tray-current-announcement");
  const take = find('[data-current-action="take_break"]');
  const pause = find('[data-current-action="pause"]');
  const pauseIcon = pause.querySelector("[data-action-icon]");
  const skip = find('[data-current-action="skip"]');
  const focusButton = find('[data-current-action="toggle_focus"]');
  const focusCard = find(".tray-current-focus");
  const focusLabel = find(".tray-current-focus-label");
  const focusTime = find(".tray-current-focus-time");
  const focusProgress = find(".tray-current-focus-progress");
  const pauseOptions = find(".tray-current-pause-options");
  const optionButtons = [...pauseOptions.querySelectorAll("button")];
  const addButtons = [...root.querySelectorAll("[data-add-minutes]")];
  const emergency = find(".tray-current-emergency");
  let snapshot;
  let recoveryTimer;
  let showRecovery = false;
  let authority;
  let focusStage;
  let recoveryDiameter;

  function clearRecovery() {
    clearTimeout(recoveryTimer);
    showRecovery = false;
    recoveryDiameter = undefined;
    note.style.removeProperty("min-height");
    announcement.textContent = "";
  }

  function paintNote(text) {
    const content = showRecovery ? t("Timer resumed") : (text || "");
    note.hidden = !content;
    note.textContent = content;
  }

  function setPauseOpen(open, restoreFocus = false) {
    if (open === !pauseOptions.hidden) return false;
    pauseOptions.hidden = !open;
    pause.setAttribute("aria-expanded", String(open));
    if (restoreFocus && !pause.disabled) pause.focus();
    onLayout();
    if (open) {
      requestAnimationFrame(() => {
        if (!pauseOptions.hidden && !root.hidden && root.scrollHeight > root.clientHeight) {
          pauseOptions.scrollIntoView({ block: "nearest", inline: "nearest" });
        }
      });
    }
    return true;
  }

  const enabled = (button) => !button.disabled && button.getAttribute("aria-disabled") !== "true";
  function setControl(button, available, busy) {
    button.disabled = !available;
    if (available && busy) button.setAttribute("aria-disabled", "true");
    else button.removeAttribute("aria-disabled");
  }

  function setLabel(button, key) {
    button.querySelector("[data-action-label]").textContent = t(key);
  }

  take.addEventListener("click", () => {
    if (enabled(take)) onAction("take_break", null);
  });
  skip.addEventListener("click", () => {
    if (enabled(skip)) onAction("skip", null);
  });
  focusButton.addEventListener("click", () => {
    if (enabled(focusButton)) onAction("toggle_focus", null);
  });
  emergency.addEventListener("click", () => {
    if (enabled(emergency) && !emergency.hidden) onEmergencyExit(snapshot.break_id ?? undefined);
  });
  for (const button of addButtons) {
    button.addEventListener("click", () => {
      if (enabled(button)) onAction("extend_break_countdown", Number(button.dataset.addMinutes));
    });
  }
  pause.addEventListener("click", () => {
    if (!enabled(pause)) return;
    if (snapshot.phase === "paused") onAction("resume", null);
    else setPauseOpen(pauseOptions.hidden);
  });
  for (const [i, button] of optionButtons.entries()) {
    button.addEventListener("click", () => {
      if (!enabled(button)) return;
      const [action, arg] = PAUSE_OPTIONS[i];
      setPauseOpen(false, true);
      onAction(action, arg);
    });
  }

  function render({ snapshot: next, summary, pending = new Set() }) {
    const state = next?.tray;
    const source = state?.ready ? state.source : null;
    const epoch = state?.ready ? state.context?.epoch : null;
    const session = state?.ready ? state.context?.session : null;
    const sameAuthority = source != null && authority?.source === source &&
      authority.epoch === epoch && authority.session === session;
    const phaseChanged = !sameAuthority || next?.phase !== snapshot?.phase;
    const targetChanged = state?.context?.cycle_id !== snapshot?.tray?.context?.cycle_id ||
      state?.context?.break_id !== snapshot?.tray?.context?.break_id ||
      state?.context?.next_kind !== snapshot?.tray?.context?.next_kind;
    if (phaseChanged) clearRecovery();
    if (sameAuthority && snapshot?.tray?.can_act && state?.can_act &&
        snapshot.phase === "paused" && next.phase === "working" && !root.hidden) {
      showRecovery = true;
      recoveryDiameter = ring.offsetWidth;
      note.style.minHeight = getComputedStyle(note).height;
      announcement.textContent = t("Timer resumed");
      recoveryTimer = setTimeout(() => {
        clearRecovery();
        paintNote("");
        onLayout();
      }, 1500);
    }
    authority = { source, epoch, session };
    snapshot = next;
    const data = countdown(snapshot);
    ring.dataset.tone = data.tone;
    ringValue.classList.toggle("tray-current-compact-value", !!data.compact);
    if (ringIcon.dataset.symbol !== data.symbol) {
      ringIcon.dataset.symbol = data.symbol;
      ringIcon.innerHTML = icon(data.symbol, 24);
    }
    ringProgress.style.transitionDuration = phaseChanged ? "0s" : "";
    ringProgress.style.strokeDashoffset = String(100 * (1 - (data.progress || 0)));
    ringProgress.style.visibility = data.progress ? "visible" : "hidden";
    ringLabel.textContent = data.label;
    ringValue.textContent = data.value;
    ringValue.hidden = !data.value;
    ringDetail.textContent = data.detail || "";
    ringDetail.hidden = !data.detail;
    paintNote(data.note);
    const scopeLabel = timerScope(snapshot?.sync);
    scope.hidden = !scopeLabel;
    scope.textContent = scopeLabel;

    const canAct = !!(state?.ready && state?.can_act);
    const paused = state?.ready && snapshot.phase === "paused";
    const onBreak = state?.ready && snapshot.phase === "break";
    const restorePauseFocus = pauseOptions.contains(document.activeElement);
    const otherPending = [...pending].some((action) => action !== "extend_break_countdown");
    const anyPending = pending.size > 0;

    take.textContent = t("Start break");
    setLabel(pause, paused ? "Continue" : "Pause");
    const pauseSymbol = paused ? "play_arrow_fill" : "pause_fill";
    if (pauseIcon.dataset.symbol !== pauseSymbol) {
      pauseIcon.dataset.symbol = pauseSymbol;
      pauseIcon.innerHTML = icon(pauseSymbol, 16);
    }
    pause.classList.toggle("tray-current-resume", !!paused);
    setLabel(skip, "Skip next");
    const focus = state?.ready && snapshot.focus;
    setLabel(focusButton, focus ? "End focus" : "Begin focus");
    focusButton.classList.toggle("tray-current-focus-active", !!focus);

    setControl(take, canAct && !onBreak, anyPending);
    setControl(pause, canAct && !onBreak, anyPending);
    setControl(skip, canAct && !onBreak && snapshot?.skip_difficulty !== "hardcore", anyPending);
    setControl(focusButton, canAct, anyPending);
    for (const [i, button] of addButtons.entries()) {
      button.textContent = t("+{n} min", { n: ADD_MINUTES[i] });
      setControl(button, canAct && !paused && !onBreak && snapshot?.can_extend_break === true, otherPending);
    }
    pauseOptions.setAttribute("aria-label", t("Pause duration"));
    for (const [i, button] of optionButtons.entries()) {
      button.textContent = t(PAUSE_OPTIONS[i][2]);
      setControl(button, canAct && !paused && !onBreak, anyPending);
    }
    if (!canAct || paused || onBreak || phaseChanged || targetChanged) setPauseOpen(false, restorePauseFocus);
    if (paused) pause.removeAttribute("aria-expanded");
    else pause.setAttribute("aria-expanded", String(!pauseOptions.hidden));

    emergency.hidden = !onBreak || state.can_emergency_exit !== true;
    const sharedOverlay = snapshot?.sync?.connection === "connected" && snapshot.sync.devices > 1;
    setLabel(emergency, sharedOverlay ? "Dismiss overlays on online devices" : "Dismiss break overlay");
    setControl(emergency, !emergency.hidden, pending.has("sync_emergency_exit"));

    focusCard.hidden = !focus;
    if (focus) {
      const stage = `${focus.cycle}:${focus.phase}`;
      focusProgress.style.transitionDuration = phaseChanged || focusStage !== stage ? "0s" : "";
      focusLabel.textContent = t("Focus session · Round {n}", { n: focus.cycle });
      focusTime.textContent = clock(focus.secs_left);
      focusProgress.style.width = `${100 * fraction(focus.secs_left, focus.total_secs)}%`;
      focusStage = stage;
    } else {
      focusStage = undefined;
    }

    find('[data-info-label="work"]').textContent = t("Current cycle elapsed");
    find('[data-info-label="next"]').textContent = t("Upcoming break");
    find('[data-info-value="work"]').textContent = state?.ready ? duration(snapshot.work_secs) : EMPTY;
    const kind = state?.ready && (BREAK_NAMES[snapshot.next_break_kind] || (snapshot.next_is_long ? "Long break" : "Break"));
    const total = state?.ready && snapshot.next_break_total_secs;
    find('[data-info-value="next"]').textContent = kind
      ? [t(kind), hasTime(total) ? duration(total) : ""].filter(Boolean).join(" · ")
      : EMPTY;
    find('[data-summary-label="screen"]').textContent = t("Screen today");
    find('[data-summary-label="rested"]').textContent = t("Rested today");
    find('[data-summary-label="score"]').textContent = t("Score today");
    find('[data-summary-value="screen"]').textContent = duration(summary?.screenSecs);
    find('[data-summary-value="rested"]').textContent = hasTime(summary?.breaksTaken)
      ? t("{n} times", { n: summary.breaksTaken }) : EMPTY;
    find('[data-summary-value="score"]').textContent = summary ? (summary.score ?? "--") : EMPTY;
    onLayout();
  }

  function fit({ maxHeight } = {}) {
    if (Number.isFinite(maxHeight)) root.style.maxHeight = `${Math.max(0, Math.floor(maxHeight))}px`;
    const maxWidth = ringHost.clientWidth;
    if (!maxWidth) return;
    const contentWidth = Math.max(ringContent.offsetWidth, ringValue.offsetWidth);
    const outerRadius = Math.hypot(contentWidth, ringContent.offsetHeight) / 2;
    const desired = recoveryDiameter || Math.max(196, Math.ceil((outerRadius + CONTENT_INSET) / INNER_RADIUS_FRACTION));
    // The picker is in flow, but its expansion should only move the content below it.
    const pickerHeight = pauseOptions.hidden ? 0 : pauseOptions.offsetHeight + 8;
    const fixedHeight = inner.offsetHeight - ring.offsetHeight - pickerHeight;
    const availableHeight = Number.isFinite(maxHeight) ? Math.floor(maxHeight) - fixedHeight : desired;
    const compact = Math.min(136, maxWidth);
    const diameter = Math.min(desired, maxWidth, Math.max(compact, availableHeight));
    const contentScale = Math.min(1, Math.max(0, diameter * INNER_RADIUS_FRACTION - CONTENT_INSET) / Math.max(1, outerRadius));

    ring.style.setProperty("--tray-current-diameter", `${diameter}px`);
    ring.style.setProperty("--tray-current-content-scale", String(contentScale));
  }

  return {
    render,
    fit,
    closePauseMenu({ restoreFocus = true } = {}) {
      return setPauseOpen(false, restoreFocus);
    },
  };
}
