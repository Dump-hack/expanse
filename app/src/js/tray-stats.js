import { icon } from "./icons.js";
import { t, locale } from "./i18n.js";
import { addDays, adherence, dayKey, heatmap, parseKey, reportDate, streaks, weeklySummary } from "./stats-logic.js";

export function scoreForDay(day, workMins) {
  const rate = adherence(day, workMins || 20);
  return {
    score: rate === null ? null : Math.round(100 * Math.max(0, rate - Math.min(0.3, (day.breaks_skipped || 0) * 0.05))),
    adherence: rate,
  };
}

const DAY_FORMAT = { dateStyle: "full" };
const WEEKDAY_FORMAT = { weekday: "short" };
const dateText = (date, format) => new Intl.DateTimeFormat(locale(), format).format(date);
const weekdayText = (date) => dateText(date, ["zh-CN", "ja"].includes(locale()) ? { weekday: "narrow" } : WEEKDAY_FORMAT);
const percent = (share) => new Intl.NumberFormat(locale(), { style: "percent", maximumFractionDigits: 0 }).format(share);
const integer = (n) => new Intl.NumberFormat(locale(), { useGrouping: false }).format(n);
const monthStart = (date, offset = 0) => new Date(date.getFullYear(), date.getMonth() + offset, 1);
const monthDays = (date) => {
  const start = monthStart(date);
  const last = addDays(monthStart(date, 1), -1);
  const count = Math.ceil((start.getDay() + last.getDate()) / 7) * 7;
  return Array.from({ length: count }, (_, index) => addDays(start, index - start.getDay()));
};

function node(tag, className, value) {
  const element = document.createElement(tag);
  if (className) element.className = className;
  if (value != null) element.textContent = value;
  return element;
}

function duration(seconds = 0) {
  const units = [["hour", Math.floor(seconds / 3600)], ["minute", Math.floor(seconds / 60) % 60]];
  const present = units.filter(([, value]) => value);
  if (!present.length) present.push(["second", Math.floor(seconds)]);
  return present.map(([unit, value]) => new Intl.NumberFormat(locale(), { style: "unit", unit, unitDisplay: "narrow" }).format(value)).join(" ");
}

const arcPoint = (radius, angle) => {
  const rad = angle * Math.PI / 180;
  return [140 + radius * Math.cos(rad), 130 + radius * Math.sin(rad)];
};

function arcPath(radius) {
  const [x, y] = arcPoint(radius, 160);
  const [endX, endY] = arcPoint(radius, 380);
  return `M ${x} ${y} A ${radius} ${radius} 0 1 1 ${endX} ${endY}`;
}

const HALOS = [[108, 30, 2.6, .55], [117, 34, 2.1, .42], [126, 38, 1.6, .3], [135, 42, 1.1, .2]];
let graphicId = 0;

function scoreGraphic(data, compact = false) {
  const { score, adherence: rate } = data;
  const id = `tray-score-${++graphicId}`;
  const strokeWidth = compact ? 18 : 14;
  const layers = [[92, `${id}-outer`, score === null ? 0 : score / 100], [66, `${id}-inner`, rate ?? 0]];
  const arcs = layers.map(([radius, color, fill], index) => {
    const d = arcPath(radius);
    return `<path class="tray-score__track tray-score__track--${index}" d="${d}"/>` +
      (fill > 0 ? `<path d="${d}" stroke="url(#${color})" pathLength="1" stroke-dasharray="${fill} 1"/>` : "");
  }).join("");
  const dots = compact ? "" : HALOS.map(([radius, count, size, opacity]) =>
    Array.from({ length: count }, (_, index) => {
      const part = index / (count - 1);
      const [cx, cy] = arcPoint(radius, 160 + 220 * part);
      const lit = score > 0 && part <= score / 100;
      const className = lit ? "tray-score__dot tray-score__dot--lit" : "tray-score__dot";
      return `<circle class="${className}" cx="${cx}" cy="${cy}" r="${size}" opacity="${lit ? opacity : opacity / 3}"/>`;
    }).join("")
  ).join("");
  const graphic = node("div", `tray-score${compact ? " tray-score--compact" : ""}${score === null ? " tray-score--empty" : ""}`);
  graphic.innerHTML = `<svg class="tray-score__arcs" viewBox="${compact ? "39 29 202 143" : "0 0 280 176"}" aria-hidden="true">
    <defs>
      <linearGradient id="${id}-outer" x1="0%" y1="100%" x2="100%" y2="0%"><stop style="stop-color:var(--score-outer-start)"/><stop offset="100%" style="stop-color:var(--score-outer-end)"/></linearGradient>
      <linearGradient id="${id}-inner" x1="0%" y1="100%" x2="100%" y2="0%"><stop style="stop-color:var(--score-inner-start)"/><stop offset="100%" style="stop-color:var(--score-inner-end)"/></linearGradient>
    </defs>${dots}<g fill="none" stroke-width="${strokeWidth}" stroke-linecap="round">${arcs}</g>
  </svg>`;
  graphic.append(node("span", "tray-score__number", score === null ? "--" : integer(score)));
  return graphic;
}

function chartCard(title, symbol, color, detail) {
  const card = node("section", "tray-stats-card");
  const header = node("header", "tray-stats-card__head");
  const badge = node("span", `tray-stats-card__icon tray-stats-card__icon--${color}`);
  badge.innerHTML = icon(symbol, 16);
  header.append(badge, node("h3", null, t(title)));
  if (detail) header.append(detail);
  card.append(header);
  return card;
}

function metricRow(label, value) {
  const row = node("div", "tray-stats-card__row");
  row.append(node("span", null, t(label)), node("strong", null, value));
  return row;
}

function weeklyCard(days, workMins, today) {
  const { thisWeek, lastWeek } = weeklySummary(days, workMins, today);
  const change = lastWeek.screen_secs > 0 ? (thisWeek.screen_secs - lastWeek.screen_secs) / lastWeek.screen_secs : null;
  const tag = change === null ? null : node("span", `tray-stats-compare${change > 0 ? " tray-stats-compare--up" : ""}`,
    `${change > 0 ? "▲ " : change < 0 ? "▼ " : ""}${percent(Math.abs(change))}`);
  if (tag) tag.setAttribute("aria-label", t("Change from previous period: {change}", { change: percent(change) }));
  const card = chartCard("Last 7 days vs previous 7 days", "calendar_month", "blue", tag);
  const chart = node("div", "tray-week");
  const pairs = Array.from({ length: 7 }, (_, index) => {
    const date = addDays(today, index - 6);
    const current = days[dayKey(date)]?.screen_secs || 0;
    const previous = days[dayKey(addDays(date, -7))]?.screen_secs || 0;
    return { date, current, previous };
  });
  const max = Math.max(1, ...pairs.map(({ current, previous }) => Math.max(current, previous)));
  for (const [index, { date, current, previous }] of pairs.entries()) {
    const column = node("div", `tray-week__column${index === 6 ? " tray-week__column--today" : ""}`);
    const bars = node("div", "tray-week__bars");
    for (const [className, seconds] of [["previous", previous], ["current", current]]) {
      const bar = node("div", `tray-week__bar tray-week__bar--${className}`);
      bar.style.height = `${100 * seconds / max}%`;
      bars.append(bar);
    }
    column.title = t("{date} · Last 7 days: {current} · Previous 7 days: {previous}", {
      date: dateText(date, DAY_FORMAT), current: duration(current), previous: duration(previous),
    });
    column.append(bars, node("span", null, weekdayText(date)));
    chart.append(column);
  }
  const legend = node("div", "tray-week__legend");
  legend.append(node("span", "tray-week__legend-current", t("Last 7 days")), node("span", "tray-week__legend-previous", t("Previous 7 days")));
  card.append(chart, legend);
  return card;
}

function streakCard(days, workMins, today) {
  const key = dayKey(today);
  const eligible = Object.fromEntries(Object.entries(days).filter(([date]) => date <= key));
  const { current, best } = streaks(eligible, workMins, today);
  const tag = node("span", "tray-stats-card__caption", t("Current {current} days · Best {best} days", { current: integer(current), best: integer(best) }));
  const card = chartCard("Break streak", "bolt", "violet", tag);
  const chart = node("div", "tray-heatmap");
  chart.setAttribute("role", "img");
  chart.setAttribute("aria-label", tag.textContent);
  const recentWeeks = heatmap(eligible, workMins, today).weeks.slice(-22);
  for (const week of recentWeeks) {
    for (const item of week) {
      const cell = node("span", `tray-heatmap__day level-${item?.level ?? 0}${item?.key === key ? " tray-heatmap__day--today" : ""}`);
      if (item) cell.title = dateText(item.date, DAY_FORMAT);
      else cell.classList.add("tray-heatmap__day--future");
      chart.append(cell);
    }
  }
  const legend = node("div", "tray-heatmap__legend");
  legend.append(node("span", null, t("Less adherence")));
  for (let level = 0; level <= 4; level++) legend.append(node("span", `tray-heatmap__day level-${level}`));
  legend.append(node("span", null, t("More adherence")));
  card.append(chart, legend);
  return card;
}

export function createTrayStats(root, { onLayout, onCalendarChange, onTransitionStart } = {}) {
  root.classList.add("tray-stats");
  root.innerHTML = `
    <div class="tray-stats__detail">
      <nav class="tray-date-nav tray-date-nav--detail">
        <button class="tray-date-nav__prev" type="button">${icon("chevron_left")}</button>
        <span class="tray-date-nav__label" aria-live="polite"></span>
        <button class="tray-date-nav__next" type="button">${icon("chevron_right")}</button>
      </nav>
      <p class="tray-stats__status" role="status" hidden></p>
      <div class="tray-stats__scroll"><div class="tray-stats__cards"></div></div>
      <button class="tray-stats__today" type="button" hidden></button>
    </div>
    <div class="tray-month" hidden>
      <nav class="tray-date-nav tray-date-nav--month">
        <button class="tray-date-nav__prev" type="button">${icon("chevron_left")}</button>
        <span class="tray-date-nav__label" aria-live="polite"></span>
        <button class="tray-date-nav__next" type="button">${icon("chevron_right")}</button>
      </nav>
      <p class="tray-stats__status" role="status" hidden></p>
      <div class="tray-month__scroll">
        <div class="tray-month__week" aria-hidden="true"></div>
        <div class="tray-month__grid"></div>
      </div>
    </div>`;

  const detail = root.querySelector(".tray-stats__detail");
  const calendar = root.querySelector(".tray-month");
  const dateNav = detail.querySelector(".tray-date-nav");
  const monthNav = calendar.querySelector(".tray-date-nav");
  const datePrev = dateNav.querySelector(".tray-date-nav__prev");
  const dateNext = dateNav.querySelector(".tray-date-nav__next");
  const monthPrev = monthNav.querySelector(".tray-date-nav__prev");
  const monthNext = monthNav.querySelector(".tray-date-nav__next");
  const detailScroll = detail.querySelector(".tray-stats__scroll");
  const backToToday = detail.querySelector(".tray-stats__today");
  const cards = detail.querySelector(".tray-stats__cards");
  const monthScroll = calendar.querySelector(".tray-month__scroll");
  const weekdays = calendar.querySelector(".tray-month__week");
  const grid = calendar.querySelector(".tray-month__grid");

  let report = null;
  let workMins = 20;
  let loading = true;
  let stale = false;
  let error = false;
  let today = new Date();
  let todayKey = dayKey(today);
  let selected = null;
  let month = monthStart(today);
  let open = false;
  let opener;
  let transition;
  let capture;
  let generation = 0;
  let detailOffset = 0;
  let detailWasVisible = true;
  let fallbackAnimations = [];
  let drawnLocale;

  const viewedKey = () => selected || todayKey;
  const scoreCell = (key) => grid.querySelector(`[data-day="${key}"]`);
  const days = () => report?.days || {};
  const noScoreText = () => t("No screen score for this day");
  const notifyLayout = () => onLayout?.();
  const message = () => {
    if (report) return stale ? t("Showing the latest available records") : "";
    if (error) return t("Could not load statistics");
    return loading ? t("Loading statistics…") : "";
  };

  function status(view) {
    const label = view.querySelector(".tray-stats__status");
    const next = message();
    if (label.textContent !== next) label.textContent = next;
    label.hidden = !next;
  }

  function drawDetail() {
    const key = viewedKey();
    const date = parseKey(key);
    const past = key < todayKey;
    const focus = document.activeElement;
    dateNav.querySelector(".tray-date-nav__label").textContent = past ? dateText(date, { weekday: "short", day: "numeric", month: "short" }) : t("Today's screen score");
    datePrev.setAttribute("aria-disabled", String(!report));
    dateNext.setAttribute("aria-disabled", String(!report));
    dateNext.disabled = !!report && !past;
    backToToday.hidden = !report || !past;
    if ((focus === dateNext && dateNext.disabled) || (focus === backToToday && backToToday.hidden)) {
      datePrev.focus({ preventScroll: true });
    }
    detail.classList.toggle("tray-stats__detail--past", !!report && past);
    status(detail);
    const values = days();
    const day = values[key];
    const data = scoreForDay(day, workMins);
    cards.replaceChildren(scoreGraphic(data));
    if (!report) return;
    if (data.score === null) {
      cards.append(node("p", "tray-stats__no-score", noScoreText()));
    } else {
      const bar = node("div", "tray-stats__adherence");
      bar.append(node("span", null, t("Break adherence")), node("strong", null, percent(data.adherence)));
      const previous = scoreForDay(values[dayKey(addDays(date, -1))], workMins).score;
      if (previous !== null && previous !== data.score) {
        const difference = data.score - previous;
        const badge = node("span", `tray-stats__delta${difference < 0 ? " tray-stats__delta--down" : ""}`,
          `${difference > 0 ? "↑" : "↓"} ${integer(Math.abs(difference))}`);
        badge.setAttribute("aria-label", t("Score change from previous day: {change}", { change: difference > 0 ? `+${difference}` : difference }));
        bar.append(badge);
      }
      cards.append(bar);
    }

    if (past && day?.incomplete_secs > 0) {
      cards.append(node("p", "tray-stats__coverage", t("This day has incomplete coverage")));
    }
    if (data.score === null) return;

    const rest = chartCard("Break statistics", "spa", "teal");
    rest.append(metricRow("Expanse breaks", integer(day.breaks_taken || 0)), metricRow("Natural breaks", integer(day.natural_breaks || 0)),
      metricRow("Skipped", integer(day.breaks_skipped || 0)));
    if (day.rest_secs > 0) rest.append(metricRow("Rest time", duration(day.rest_secs)));
    const screen = chartCard("Screen time", "desktop_windows", "gold");
    screen.append(metricRow("Total screen time", duration(day.screen_secs)), metricRow("Longest stretch", duration(day.longest_stretch_secs)));
    cards.append(rest, screen, weeklyCard(values, workMins, today), streakCard(values, workMins, today));
  }

  function drawMonth() {
    const focused = document.activeElement?.dataset.day;
    monthNav.querySelector(".tray-date-nav__label").textContent = dateText(month, { year: "numeric", month: "long" });
    monthPrev.setAttribute("aria-disabled", String(!report));
    monthNext.setAttribute("aria-disabled", String(!report));
    monthNext.disabled = !!report && dayKey(month) >= dayKey(monthStart(today));
    status(calendar);
    const firstSunday = new Date(2024, 0, 7);
    weekdays.replaceChildren(...Array.from({ length: 7 }, (_, index) =>
      node("span", null, weekdayText(addDays(firstSunday, index)))));
    const cells = monthDays(month).map((date) => {
      const key = dayKey(date);
      const button = node("button", "tray-month__day");
      const today = key === todayKey;
      const isSelected = key === viewedKey();
      const future = !!report && key > todayKey;
      const data = scoreForDay(future ? null : days()[key], workMins);
      button.type = "button";
      button.dataset.day = key;
      button.disabled = future;
      if (!report) {
        button.setAttribute("aria-disabled", "true");
        button.tabIndex = -1;
      }
      button.classList.toggle("tray-month__day--outside", date.getMonth() !== month.getMonth());
      button.classList.toggle("tray-month__day--scored", data.score !== null);
      button.classList.toggle("tray-month__day--selected", isSelected);
      if (report && today) button.setAttribute("aria-current", "date");
      button.setAttribute("aria-pressed", isSelected);
      const scoreLabel = data.score === null ? noScoreText() : t("Screen score: {score}", { score: integer(data.score) });
      button.setAttribute("aria-label", `${dateText(date, DAY_FORMAT)} · ${report ? scoreLabel : message()}`);
      button.append(node("span", "tray-month__day-number", integer(date.getDate())), scoreGraphic(data, true));
      return button;
    });
    grid.replaceChildren(...cells);
    if (focused) {
      const same = scoreCell(focused);
      (same && !same.disabled ? same : scoreCell(viewedKey()) || monthPrev).focus({ preventScroll: true });
    }
  }

  function drawLabels() {
    drawnLocale = locale();
    dateNav.setAttribute("aria-label", t("Browse statistics by day"));
    monthNav.setAttribute("aria-label", t("Browse statistics by month"));
    datePrev.setAttribute("aria-label", t("Previous day"));
    dateNext.setAttribute("aria-label", t("Next day"));
    monthPrev.setAttribute("aria-label", t("Previous month"));
    monthNext.setAttribute("aria-label", t("Next month"));
    backToToday.textContent = t("Back to today");
  }

  function setDay(key) {
    selected = key === todayKey ? null : key;
    drawDetail();
    detailScroll.scrollTop = 0;
    notifyLayout();
  }

  function shiftDay(amount) {
    const key = dayKey(addDays(parseKey(viewedKey()), amount));
    if (report && key <= todayKey) setDay(key);
  }

  function shiftMonth(amount) {
    const next = monthStart(month, amount);
    const movingPast = dayKey(next) > dayKey(monthStart(today));
    if (!report || movingPast) return;
    month = next;
    const focus = document.activeElement;
    drawMonth();
    monthScroll.scrollTop = 0;
    if (focus === monthNext && monthNext.disabled) monthPrev.focus({ preventScroll: true });
    notifyLayout();
  }

  function scoreVisible(graphic) {
    if (!graphic) return false;
    const rect = graphic.getBoundingClientRect();
    const clip = (detail.hidden ? monthScroll : detailScroll).getBoundingClientRect();
    return rect.width > 0 && rect.top >= clip.top && rect.bottom <= clip.bottom;
  }

  function markGraphic(graphic, name) {
    graphic.querySelector(".tray-score__arcs").style.viewTransitionName = name ? "tray-score-arcs" : "";
    graphic.querySelector(".tray-score__number").style.viewTransitionName = name ? "tray-score-number" : "";
  }

  function restoreFocus(opening) {
    if (opening) {
      const cell = scoreCell(viewedKey());
      if (cell) {
        const tile = cell.getBoundingClientRect();
        const viewport = monthScroll.getBoundingClientRect();
        if (tile.top < viewport.top) monthScroll.scrollTop += tile.top - viewport.top;
        else if (tile.bottom > viewport.bottom) monthScroll.scrollTop += tile.bottom - viewport.bottom;
        cell.focus({ preventScroll: true });
      } else {
        monthPrev.focus({ preventScroll: true });
      }
    } else {
      (opener?.isConnected && !opener.disabled ? opener : datePrev).focus({ preventScroll: true });
    }
  }

  function fadeViews(from, to, token) {
    const finish = () => {
      if (generation !== token) return;
      from.hidden = true;
      from.classList.remove("tray-stats__departing");
      for (const animation of fallbackAnimations) animation.cancel();
      fallbackAnimations = [];
      notifyLayout();
    };
    if (!from.animate) {
      finish();
      return;
    }
    from.hidden = false;
    from.classList.add("tray-stats__departing");
    const timing = { duration: 300, easing: "cubic-bezier(0.2, 0.75, 0.25, 1)", fill: "both" };
    fallbackAnimations = [
      from.animate([{ opacity: 1 }, { opacity: 0 }], timing),
      to.animate([{ opacity: 0 }, { opacity: 1 }], timing),
    ];
    Promise.allSettled(fallbackAnimations.map((animation) => animation.finished)).then(finish);
  }

  function switchView(opening, { key, trigger, animate = true, restore = true } = {}) {
    // A skipped browser transition can still run its update callback.
    const token = ++generation;
    const from = opening ? detail : calendar;
    const to = opening ? calendar : detail;
    transition?.skipTransition();
    transition = undefined;
    for (const animation of fallbackAnimations) animation.cancel();
    fallbackAnimations = [];
    from.classList.remove("tray-stats__departing");
    to.classList.remove("tray-stats__departing");
    root.style.viewTransitionName = "";
    root.querySelectorAll(".tray-score").forEach((graphic) => markGraphic(graphic, false));
    finishCapture();

    const anchorKey = key || viewedKey();
    if (opening) {
      opener = trigger || document.activeElement;
      detailOffset = detailScroll.scrollTop;
      detailWasVisible = scoreVisible(detail.querySelector(".tray-score"));
      month = monthStart(parseKey(anchorKey));
      monthScroll.scrollTop = 0;
      drawMonth();
    }
    const source = opening ? detail.querySelector(".tray-score") : scoreCell(anchorKey)?.querySelector(".tray-score");
    open = opening;
    const update = () => {
      if (key) selected = key < todayKey ? key : null;
      if (!opening) {
        drawDetail();
      }
      from.hidden = true;
      from.inert = true;
      to.hidden = false;
      to.inert = false;
      if (!opening) detailScroll.scrollTop = key ? 0 : detailOffset;
      onCalendarChange?.(opening);
      if (restore) restoreFocus(opening);
    };

    if (!animate || window.matchMedia("(prefers-reduced-motion: reduce)").matches || from.hidden) {
      update();
      notifyLayout();
      return;
    }

    const canShare = document.startViewTransition && (opening || key || detailWasVisible) && scoreVisible(source);
    if (canShare || from.animate) onTransitionStart?.();
    if (canShare) {
      root.style.viewTransitionName = "tray-stats-content";
      markGraphic(source, true);
      capture = {};
      const shared = document.startViewTransition(() => {
        if (generation !== token) return;
        markGraphic(source, false);
        update();
        const target = opening ? scoreCell(anchorKey)?.querySelector(".tray-score") : detail.querySelector(".tray-score");
        if (scoreVisible(target)) {
          markGraphic(target, true);
        } else {
          shared.skipTransition();
          fadeViews(from, to, token);
        }
      });
      transition = shared;
      const afterCapture = () => {
        if (generation === token) finishCapture();
      };
      shared.ready.then(afterCapture, afterCapture);
      shared.finished.catch(() => {}).then(() => {
        if (generation !== token) return;
        transition = undefined;
        root.style.viewTransitionName = "";
        root.querySelectorAll(".tray-score").forEach((graphic) => markGraphic(graphic, false));
        if (!fallbackAnimations.length) notifyLayout();
      });
      return;
    }

    update();
    fadeViews(from, to, token);
  }

  function finishCapture() {
    const pending = capture?.pending;
    capture = undefined;
    if (pending) render(pending);
  }

  function render(input) {
    // Report refreshes can replace the named SVG and score before the browser captures them.
    if (capture) {
      capture.pending = input;
      return;
    }
    const { report: nextReport = null, workMins: nextWorkMins = 20, loading: nextLoading = false,
      stale: nextStale = false, error: nextError = false } = input;
    const date = nextReport ? reportDate(nextReport) : today;
    const key = dayKey(date);
    const localeChanged = drawnLocale !== locale();
    const dataChanged = report !== nextReport || workMins !== nextWorkMins || todayKey !== key;
    if (!localeChanged && !dataChanged && loading === nextLoading && stale === nextStale && error === nextError) return;
    const previousDate = viewedKey();
    const previousMonth = dayKey(month);
    const followsViewedDate = previousMonth === dayKey(monthStart(parseKey(previousDate)));
    const selectionIsFuture = selected && selected > key;
    today = date;
    todayKey = key;
    report = nextReport;
    workMins = nextWorkMins;
    loading = nextLoading;
    stale = nextStale;
    error = nextError;
    if (localeChanged) drawLabels();
    if (selectionIsFuture) {
      selected = null;
      detailScroll.scrollTop = 0;
    }
    if (open && nextReport && (selectionIsFuture || (followsViewedDate && previousDate !== viewedKey()))) {
      month = monthStart(parseKey(viewedKey()));
    }
    if (dayKey(month) > dayKey(monthStart(today))) month = monthStart(today);
    if (dayKey(month) !== previousMonth) monthScroll.scrollTop = 0;
    if (dataChanged || localeChanged) {
      drawDetail();
      if (open) drawMonth();
    } else {
      status(detail);
      if (open && !report) drawMonth();
      else if (open) status(calendar);
    }
    notifyLayout();
  }

  datePrev.addEventListener("click", () => shiftDay(-1));
  dateNext.addEventListener("click", () => shiftDay(1));
  monthPrev.addEventListener("click", () => shiftMonth(-1));
  monthNext.addEventListener("click", () => shiftMonth(1));
  backToToday.addEventListener("click", () => setDay(todayKey));
  grid.addEventListener("click", (event) => {
    const cell = event.target.closest(".tray-month__day");
    if (open && report && cell && !cell.disabled) switchView(false, { key: cell.dataset.day });
  });

  drawLabels();
  drawDetail();

  return {
    render,
    invalidateLabels() { drawnLocale = undefined; },
    get calendarOpen() { return open; },
    get transitioning() { return !!transition || fallbackAnimations.length > 0; },
    get canOpenCalendar() { return !!report; },
    toggleCalendar({ opener } = {}) {
      if (open) {
        switchView(false);
        return true;
      }
      if (!report) return false;
      switchView(true, { trigger: opener });
      return true;
    },
    closeCalendar(options) {
      if (!open) return false;
      switchView(false, options);
      return true;
    },
  };
}
