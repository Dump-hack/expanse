import { t, tr } from "./i18n.js";

// Thin wrapper around the Tauri globals (withGlobalTauri = true).
const T = window.__TAURI__;
let snapshot;
export async function invoke(cmd, args) {
  const value = await T.core.invoke(cmd, args);
  if (cmd === "get_state") snapshot = value;
  return value;
}
export const listen = (ev, cb) => T.event.listen(ev, (e) => {
  if (ev === "state") snapshot = e.payload;
  cb(e.payload);
});

let messageTimer;
let pendingActions = 0;
function actionFeedback(message, timed = true) {
  let feedback = document.getElementById("syncActionFeedback");
  if (!feedback && !message) return;
  if (!feedback) {
    feedback = document.createElement("div");
    feedback.id = "syncActionFeedback";
    feedback.setAttribute("role", "status");
    document.body.append(feedback);
  }
  clearTimeout(messageTimer);
  feedback.textContent = message;
  feedback.hidden = !message;
  if (message && timed) messageTimer = setTimeout(() => { feedback.hidden = true; }, 5000);
}

export async function action(name, arg = null, { breakId, occurrenceId, reminderId, trayContext } = {}) {
  const shared = !!(snapshot?.break_id || snapshot?.sync || breakId || occurrenceId);
  if (shared) {
    pendingActions++;
    if (name !== "reminder_done") actionFeedback(t("Processing…"), false);
  }
  try {
    await requestAction(name, arg, { breakId, occurrenceId, reminderId, trayContext });
    if (shared && pendingActions === 1) actionFeedback("");
    return true;
  } catch (e) {
    // A completed or expired reminder is no longer actionable. Let the
    // caller close it without resubmitting or crediting another completion.
    if ((name === "reminder_done" || name === "reminder_dismiss") && String(e) === "State updated") {
      if (shared && pendingActions === 1) actionFeedback("");
      return true;
    }
    actionFeedback(tr(String(e)));
    return false;
  } finally {
    if (shared) pendingActions--;
  }
}

export function requestAction(name, arg = null, { breakId, occurrenceId, reminderId, trayContext } = {}) {
  if (!trayContext && ["skip", "skip_held", "end_break"].includes(name)) breakId ??= snapshot?.break_id;
  return invoke("action", { name, arg, breakId, occurrenceId, reminderId, trayContext });
}

export function applyTheme(theme) {
  const root = document.documentElement;
  if (theme === "light" || theme === "dark") root.dataset.theme = theme;
  else delete root.dataset.theme;
}

export function fmtClock(secs) {
  secs = Math.max(0, Math.round(secs));
  const h = Math.floor(secs / 3600);
  const m = Math.floor((secs % 3600) / 60);
  const s = secs % 60;
  if (h) return `${h}:${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}`;
  return `${m}:${String(s).padStart(2, "0")}`;
}

export function fmtHuman(secs) {
  secs = Math.max(0, Math.round(secs));
  if (secs < 60) return `${secs}s`;
  const h = Math.floor(secs / 3600);
  const m = Math.round((secs % 3600) / 60);
  return h ? `${h}h ${m}m` : `${m} min`;
}
