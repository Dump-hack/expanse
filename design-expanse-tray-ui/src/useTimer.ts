import { useEffect, useReducer } from "react";

export const INTERVAL = 20 * 60; // 20 分钟
export const SHORT = 20; // 20 秒短休息
export const LONG = 60; // 演示用长休息
export const FOCUS = 25 * 60; // 番茄钟

export type Mode = "run" | "paused" | "break";
export type PauseDuration = 30 | 60 | 120 | "tomorrow" | "manual";
type Pause = { deadline: number; total: number; remaining: number } | { deadline: null };

export type TimerState = {
  mode: Mode;
  remaining: number;
  total: number;
  pause: Pause | null;
  breakRemain: number;
  breakTotal: number;
  breakKind: "short" | "long";
  screenSec: number;
  focusSec: number;
  breaksToday: number;
  focus: { on: boolean; remain: number; round: number };
  toast: { id: number; text: string; kind?: "resume" } | null;
};

const initial: TimerState = {
  mode: "run",
  remaining: 19 * 60 + 42,
  total: INTERVAL,
  pause: null,
  breakRemain: 0,
  breakTotal: SHORT,
  breakKind: "short",
  screenSec: 192 * 60,
  focusSec: 23 * 60,
  breaksToday: 4,
  focus: { on: false, remain: FOCUS, round: 1 },
  toast: null,
};

export type TimerAction =
  | { type: "tick"; now: number }
  | { type: "add"; min: number }
  | { type: "startBreak" }
  | { type: "skip" }
  | { type: "pause"; duration: PauseDuration; now: number }
  | { type: "resume" }
  | { type: "toggleFocus" }
  | { type: "ff" }
  | { type: "reset" }
  | { type: "toast"; text: string }
  | { type: "clearToast"; id: number };

let toastId = 1;
const toast = (text: string, kind?: "resume") => ({ id: toastId++, text, kind });

export const nextKind = (breaksToday: number): "short" | "long" => ((breaksToday + 1) % 3 === 0 ? "long" : "short");

const beginBreak = (s: TimerState): TimerState => {
  const kind = nextKind(s.breaksToday);
  const dur = kind === "long" ? LONG : SHORT;
  return { ...s, mode: "break", pause: null, breakKind: kind, breakTotal: dur, breakRemain: dur, toast: null };
};

const resume = (s: TimerState): TimerState => ({
  ...s,
  mode: "run",
  pause: null,
  toast: toast("已恢复计时", "resume"),
});

function beginPause(duration: PauseDuration, now: number): Pause {
  if (duration === "manual") return { deadline: null };
  const deadline = duration === "tomorrow"
    ? new Date(now).setHours(24, 0, 0, 0)
    : now + duration * 60 * 1000;
  const total = Math.ceil((deadline - now) / 1000);
  return { deadline, total, remaining: total };
}

const reducer = (s: TimerState, a: TimerAction): TimerState => {
  switch (a.type) {
    case "tick": {
      if (s.pause) {
        if (s.pause.deadline === null) return s;
        const remaining = Math.min(s.pause.total, Math.ceil((s.pause.deadline - a.now) / 1000));
        if (remaining <= 0) return resume(s);
        if (remaining === s.pause.remaining) return s;
        return { ...s, pause: { ...s.pause, remaining } };
      }
      let n = s;
      if (n.focus.on) {
        const remain = n.focus.remain - 1;
        n =
          remain <= 0
            ? { ...n, focus: { on: false, remain: FOCUS, round: n.focus.round + 1 }, toast: toast("专注时段完成，干得漂亮 🎉") }
            : { ...n, focus: { ...n.focus, remain } };
      }
      if (n.mode === "break") {
        const br = n.breakRemain - 1;
        if (br > 0) return { ...n, breakRemain: br };
        return {
          ...n,
          mode: "run",
          breakRemain: 0,
          remaining: INTERVAL,
          total: INTERVAL,
          focusSec: 0,
          breaksToday: n.breaksToday + 1,
          toast: toast("休息完成，眼睛舒服多了 👀"),
        };
      }
      const rem = n.remaining - 1;
      n = { ...n, screenSec: n.screenSec + 1, focusSec: n.focusSec + 1 };
      if (rem > 0) return { ...n, remaining: rem };
      return beginBreak({ ...n, remaining: 0 });
    }
    case "add": {
      if (s.mode !== "run") return s;
      const remaining = s.remaining + a.min * 60;
      return { ...s, remaining, total: Math.max(s.total, remaining), toast: toast(`已推迟 ${a.min} 分钟`) };
    }
    case "startBreak":
      return beginBreak(s);
    case "skip":
      if (s.mode === "break")
        return { ...s, mode: "run", remaining: INTERVAL, total: INTERVAL, breakRemain: 0, toast: toast("已跳过本次休息") };
      return { ...s, mode: "run", pause: null, remaining: INTERVAL, total: INTERVAL, toast: toast("已跳过，下次休息在 20 分钟后") };
    case "pause":
      if (s.mode !== "run") return s;
      return {
        ...s,
        mode: "paused",
        pause: beginPause(a.duration, a.now),
        toast: null,
      };
    case "resume":
      return s.mode === "paused" ? resume(s) : s;
    case "toggleFocus":
      return s.focus.on
        ? { ...s, focus: { ...s.focus, on: false, remain: FOCUS }, toast: toast("已结束专注会话") }
        : { ...s, focus: { ...s.focus, on: true, remain: FOCUS }, toast: toast("专注会话开始 · 25 分钟") };
    case "ff":
      return s.mode === "run" ? { ...s, remaining: 6, total: Math.max(s.total, INTERVAL) } : s;
    case "reset":
      return { ...initial, toast: null };
    case "toast":
      return { ...s, toast: toast(a.text) };
    case "clearToast":
      return s.toast && s.toast.id === a.id ? { ...s, toast: null } : s;
  }
};

export const useTimer = () => {
  const [state, dispatch] = useReducer(reducer, initial);
  const pauseDeadline = state.pause?.deadline;

  useEffect(() => {
    if (pauseDeadline === null) return;
    const t = setInterval(() => dispatch({ type: "tick", now: Date.now() }), 1000);
    return () => clearInterval(t);
  }, [pauseDeadline]);

  useEffect(() => {
    if (!state.toast) return;
    const id = state.toast.id;
    const t = setTimeout(() => dispatch({ type: "clearToast", id }), state.toast.kind === "resume" ? 1500 : 2600);
    return () => clearTimeout(t);
  }, [state.toast]);

  return { state, dispatch };
};

export const mmss = (sec: number) => {
  const s = Math.max(0, Math.ceil(sec));
  return `${String(Math.floor(s / 60)).padStart(2, "0")}:${String(s % 60).padStart(2, "0")}`;
};

export const pauseClock = (sec: number) => {
  const hours = Math.floor(sec / 3600);
  return hours > 0 ? `${hours}:${mmss(sec % 3600)}` : mmss(sec);
};
