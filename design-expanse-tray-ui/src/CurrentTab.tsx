import { useEffect, useLayoutEffect, useRef, useState, type Dispatch, type SetStateAction } from "react";
import { BoltIcon, EyeIcon, HourglassIcon, LeafIcon, PauseIcon, PlayIcon, SkipIcon, TimerIcon } from "./icons";
import { FOCUS, mmss, nextKind, pauseClock, type PauseDuration, type TimerAction, type TimerState } from "./useTimer";
import { fmt } from "./data";

export const BASE_COUNTDOWN_DIAMETER = 196;

type CountdownFit = { diameter: number; scale: number };
type Props = {
  s: TimerState;
  dispatch: Dispatch<TimerAction>;
  open: boolean;
  score: number | null;
  setCountdownFit: Dispatch<SetStateAction<CountdownFit>>;
};

const RING_VIEWBOX_SIZE = 200;
const RING_CENTER = RING_VIEWBOX_SIZE / 2;
const RING_RADIUS = 93;
const RING_STROKE_WIDTH = 9;
const INNER_RADIUS_RATIO = (RING_RADIUS - RING_STROKE_WIDTH / 2) / RING_VIEWBOX_SIZE;
const CONTENT_GAP = 6;
const MIN_COMPACT_DIAMETER = 136;

const PAUSE_OPTIONS: { label: string; duration: PauseDuration }[] = [
  { label: "30 分钟", duration: 30 },
  { label: "1 小时", duration: 60 },
  { label: "2 小时", duration: 120 },
  { label: "至明天", duration: "tomorrow" },
  { label: "直到我恢复", duration: "manual" },
];

const TIPS = [
  "看向 20 英尺（约 6 米）外的物体",
  "慢慢眨眼 10 次，让眼睛重新湿润",
  "放松肩膀，深呼吸，把视线放远",
  "望向窗外，找一个最远的点盯住它",
];

export function CurrentTab({ s, dispatch, open, score, setCountdownFit }: Props) {
  const currentView = useRef<HTMLElement>(null);
  const ringArea = useRef<HTMLDivElement>(null);
  const ringContent = useRef<HTMLDivElement>(null);
  const pauseButton = useRef<HTMLButtonElement>(null);
  const pauseOptions = useRef<HTMLDivElement>(null);
  const [pauseMenuOpen, setPauseMenuOpen] = useState(false);
  const isBreak = s.mode === "break";
  const paused = s.pause !== null;
  const timedPause = s.pause && s.pause.deadline !== null ? s.pause : null;
  const manualPause = paused && !timedPause;
  const showPauseMenu = open && s.mode === "run" && pauseMenuOpen;
  const nextBreakText = mmss(s.remaining);
  const remaining = timedPause?.remaining ?? (isBreak ? s.breakRemain : s.remaining);
  const total = timedPause?.total ?? (isBreak ? s.breakTotal : s.total);
  const pct = (remaining / total) * 100;
  const timeText = timedPause ? pauseClock(remaining) : isBreak ? String(remaining) : nextBreakText;
  const pauseFontSize = timedPause && timeText.length > 5 ? `${5 / timeText.length}em` : undefined;
  const resumeFeedback = s.toast?.kind === "resume" ? s.toast.text : null;
  const kind = nextKind(s.breaksToday);
  const focusMin = Math.floor(s.focusSec / 60);
  const screenMin = Math.floor(s.screenSec / 60);

  useEffect(() => {
    if (!open || s.mode !== "run") setPauseMenuOpen(false);
  }, [open, s.mode]);

  const closePauseMenu = () => {
    setPauseMenuOpen(false);
    pauseButton.current?.focus({ preventScroll: true });
  };

  useLayoutEffect(() => {
    const view = currentView.current;
    const panel = view?.closest<HTMLElement>(".pop");
    const area = ringArea.current;
    const content = ringContent.current;
    if (!panel || !view || !area || !content) return;

    const fit = () => {
      const available = area.clientWidth;
      const contentRadius = Math.hypot(content.offsetWidth, content.offsetHeight) / 2;
      if (!available || !contentRadius) return;

      // Reserve room for the header, controls and summary, even when the view already scrolls.
      const maxPanelHeight = parseFloat(getComputedStyle(panel).maxHeight);
      const areaStyle = getComputedStyle(area);
      const ringPadding = parseFloat(areaStyle.paddingTop) + parseFloat(areaStyle.paddingBottom);
      // Let the temporary pause menu scroll with the rest of the content instead of resizing the ring.
      const menu = pauseOptions.current;
      const menuHeight = menu ? menu.offsetHeight + parseFloat(getComputedStyle(menu).marginTop) : 0;
      const outsideRing = panel.offsetHeight - view.clientHeight + view.scrollHeight - area.offsetHeight + ringPadding - menuHeight;
      const heightLimit = Number.isFinite(maxPanelHeight)
        ? Math.max(MIN_COMPACT_DIAMETER, Math.floor(maxPanelHeight - outsideRing - 1))
        : Infinity;

      // Keep the corners of the centered stack inside the ring's inner edge.
      const needed = Math.ceil((contentRadius + CONTENT_GAP) / INNER_RADIUS_RATIO);
      const diameter = Math.min(available, heightLimit, Math.max(BASE_COUNTDOWN_DIAMETER, needed));
      const scale = Math.min(1, Math.max(0, (diameter * INNER_RADIUS_RATIO - CONTENT_GAP) / contentRadius));
      setCountdownFit((previous) =>
        previous.diameter === diameter && previous.scale === scale ? previous : { diameter, scale },
      );
    };

    fit();
    pauseOptions.current?.scrollIntoView({ block: "nearest" });
    const observer = new ResizeObserver(fit);
    observer.observe(view);
    observer.observe(content);
    for (const child of view.children) observer.observe(child);
    window.addEventListener("resize", fit);
    return () => {
      observer.disconnect();
      window.removeEventListener("resize", fit);
    };
  }, [isBreak, paused, showPauseMenu, s.focus.on, timeText.length, setCountdownFit]);

  return (
    <section
      className="cur"
      data-mode={s.mode}
      ref={currentView}
      onKeyDown={(event) => {
        if (!showPauseMenu || event.key !== "Escape") return;
        event.stopPropagation();
        closePauseMenu();
      }}
    >
      <div className="ring-wrap" ref={ringArea}>
        <svg viewBox={`0 0 ${RING_VIEWBOX_SIZE} ${RING_VIEWBOX_SIZE}`} strokeWidth={RING_STROKE_WIDTH} className="countdown-ring" aria-hidden="true">
          <defs>
            <linearGradient id="ringRun" x1="0" y1="0" x2="1" y2="1">
              <stop offset="0" stopColor="#5eead4" />
              <stop offset="1" stopColor="#38bdf8" />
            </linearGradient>
            <linearGradient id="ringBreak" x1="0" y1="0" x2="1" y2="1">
              <stop offset="0" stopColor="#c4b5fd" />
              <stop offset="1" stopColor="#f0abfc" />
            </linearGradient>
            {/* Compensate for the circle rotation to keep the gradient left to right. */}
            <linearGradient id="ringPause" x1="0" y1="0" x2="0" y2="1">
              <stop offset="0" stopColor="#b58b1b" />
              <stop offset="1" stopColor="#f1d170" />
            </linearGradient>
          </defs>
          <circle className="ring-track" cx={RING_CENTER} cy={RING_CENTER} r={RING_RADIUS} pathLength={100} />
          {!manualPause && <circle
            key={paused ? "pause" : "regular"}
            className="ring-bar"
            cx={RING_CENTER}
            cy={RING_CENTER}
            r={RING_RADIUS}
            pathLength={100}
            stroke={paused ? "url(#ringPause)" : isBreak ? "url(#ringBreak)" : "url(#ringRun)"}
            strokeDasharray={`${paused ? pct : Math.max(pct, 0.6)} 100`}
            transform={`rotate(-90 ${RING_CENTER} ${RING_CENTER})`}
          />}
        </svg>

        <div className="ring-center" ref={ringContent}>
          <span className="ring-icon">
            {isBreak ? <EyeIcon size={24} /> : paused ? <PauseIcon size={22} /> : <HourglassIcon size={22} />}
          </span>
          <span className="ring-label">
            {isBreak ? (s.breakKind === "long" ? "长休息 · 看向远方" : "短休息 · 看向远方") : paused ? "已暂停" : "距下次休息"}
          </span>
          <span className="ring-time">
            {manualPause ? (
              <span className="ring-manual">等待手动恢复</span>
            ) : (
              <span style={pauseFontSize ? { fontSize: pauseFontSize } : undefined}>{timeText}</span>
            )}
            {paused && <span className="ring-time-reserve" aria-hidden="true">{nextBreakText}</span>}
          </span>
          {isBreak ? (
            <span className="ring-unit">秒</span>
          ) : (
            <span className="pause-caption" aria-hidden={!timedPause}>后自动恢复</span>
          )}
        </div>
      </div>

      {!isBreak && (
        <div className="pause-details" role="status" data-resumed={resumeFeedback !== null}>
          {paused ? `恢复后 · 距下次休息 ${nextBreakText}` : resumeFeedback}
        </div>
      )}

      {/* 主操作 */}
      {isBreak ? (
        <div className="pills">
          <button className="pill primary" onClick={() => dispatch({ type: "skip" })}>
            跳过本次休息
          </button>
        </div>
      ) : (
        <div className="pills">
          <button className="pill primary" onClick={() => dispatch({ type: "startBreak" })}>
            开始休息
          </button>
          {[1, 5, 15].map((m) => (
            <button key={m} className="pill ghost" disabled={paused} onClick={() => dispatch({ type: "add", min: m })}>
              +{m}分
            </button>
          ))}
        </div>
      )}

      {isBreak ? (
        <div className="tip">
          <span className="tip-dot" />
          {TIPS[s.breaksToday % TIPS.length]}
        </div>
      ) : (
        <div className="quick">
          <button
            ref={pauseButton}
            className={paused ? "q resume" : "q"}
            aria-expanded={paused ? undefined : showPauseMenu}
            aria-controls={showPauseMenu ? "pause-options" : undefined}
            onClick={() => {
              if (paused) dispatch({ type: "resume" });
              else {
                pauseButton.current?.focus({ preventScroll: true });
                setPauseMenuOpen((value) => !value);
              }
            }}
          >
            {paused ? <PlayIcon size={15} /> : <PauseIcon size={15} />}
            {paused ? "继续" : "暂停"}
          </button>
          <button className="q" onClick={() => dispatch({ type: "skip" })}>
            <SkipIcon size={15} />
            跳过这次
          </button>
          <button className={`q ${s.focus.on ? "on" : ""}`} onClick={() => dispatch({ type: "toggleFocus" })}>
            <TimerIcon size={15} />
            {s.focus.on ? "结束专注" : "专注会话"}
          </button>
        </div>
      )}

      {showPauseMenu && (
        <div className="pause-options" id="pause-options" role="group" aria-label="暂停时长" ref={pauseOptions}>
          {PAUSE_OPTIONS.map(({ duration, label }) => (
            <button
              key={duration}
              className="q"
              onClick={() => {
                closePauseMenu();
                dispatch({ type: "pause", duration, now: Date.now() });
              }}
            >
              {label}
            </button>
          ))}
        </div>
      )}

      {/* 专注会话（番茄钟） */}
      {s.focus.on && (
        <div className="focus-card">
          <div className="focus-top">
            <span>专注会话 · 第 {s.focus.round} 轮</span>
            <b>{mmss(s.focus.remain)}</b>
          </div>
          <div className="bar">
            <i style={{ width: `${(s.focus.remain / FOCUS) * 100}%` }} />
          </div>
        </div>
      )}

      <div className="cards">
        <div className="row-card">
          <span className="app-ico amber">
            <BoltIcon size={18} />
          </span>
          <span className="row-title">当前专注时间</span>
          <b className="row-val">{focusMin < 1 ? "不到 1分" : fmt(focusMin)}</b>
        </div>
        <div className="row-card">
          <span className="app-ico teal">
            <LeafIcon size={18} />
          </span>
          <span className="row-title">即将到来的休息</span>
          <b className="row-val">
            {kind === "long" ? "长休息" : "短休息"}
            <i className="sep" />
            {kind === "long" ? "1分" : "20秒"}
          </b>
        </div>
      </div>

      <div className="tiles">
        <div className="tile">
          <small>今日屏幕</small>
          <b>{fmt(screenMin)}</b>
        </div>
        <div className="tile">
          <small>已休息</small>
          <b>
            {s.breaksToday}
            <em> 次</em>
          </b>
        </div>
        <div className="tile">
          <small>今日评分</small>
          <b className="accent">{score ?? "—"}</b>
        </div>
      </div>
    </section>
  );
}
