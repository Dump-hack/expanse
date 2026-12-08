import { useCallback, useEffect, useRef, useState, type CSSProperties } from "react";
import { flushSync } from "react-dom";
import { ArrowLeft, BatteryIcon, BellIcon, CalendarIcon, CheckIcon, GearIcon, LogoIcon, MoonIcon, PowerIcon, RefreshIcon, SlidersIcon, SunIcon, TimerIcon, TrayIcon, WifiIcon } from "./icons";
import { BASE_COUNTDOWN_DIAMETER, CurrentTab } from "./CurrentTab";
import { MonthCalendar } from "./MonthCalendar";
import { StatsTab } from "./StatsTab";
import { useTimer } from "./useTimer";
import { EMPTY_REPORT, dateKey, dayScore, type LocalStatsReport } from "./data";

export default function App() {
  const { state, dispatch } = useTimer();
  const [theme, setTheme] = useState<"dark" | "light">("dark");
  const [open, setOpen] = useState(true);
  const [tab, setTab] = useState<"current" | "stats">("current");
  const [historyDate, setHistoryDate] = useState<string | null>(null);
  const [calOpen, setCalOpen] = useState(false);
  const [calendarMotionDate, setCalendarMotionDate] = useState<string | null>(null);
  const calendarTransition = useRef<{ animation: ViewTransition; open: boolean } | null>(null);
  const [menu, setMenu] = useState(false);
  const wrap = useRef<HTMLDivElement>(null);
  const [now, setNow] = useState(new Date());
  const [report, setReport] = useState<LocalStatsReport>(EMPTY_REPORT);
  const [countdownFit, setCountdownFit] = useState({ diameter: BASE_COUNTDOWN_DIAMETER, scale: 1 });

  const notify = (text: string) => dispatch({ type: "toast", text });
  const today = report.reportDay ?? dateKey(now);
  const selectedDate = historyDate && historyDate < today ? historyDate : today;
  const calendarVisible = tab === "stats" && calOpen;
  const getDay = (date: string) => dayScore(report.days[date], report.workMins);
  const todayScore = getDay(today);

  const changeCalendar = useCallback((nextOpen: boolean, date?: string) => {
    const update = () => {
      if (date !== undefined) setHistoryDate(date < today ? date : null);
      setCalOpen(nextOpen);
    };

    calendarTransition.current?.animation.skipTransition();
    calendarTransition.current = null;
    if (!open || nextOpen === calOpen || !document.startViewTransition ||
        matchMedia("(prefers-reduced-motion: reduce)").matches) {
      setCalendarMotionDate(null);
      update();
      return;
    }

    flushSync(() => setCalendarMotionDate(date ?? selectedDate));
    const animation = document.startViewTransition(() => {
      if (calendarTransition.current?.animation === animation) flushSync(update);
    });
    calendarTransition.current = { animation, open: nextOpen };
    const finish = () => {
      if (calendarTransition.current?.animation !== animation) return;
      calendarTransition.current = null;
      setCalendarMotionDate(null);
    };
    void animation.ready.catch(() => {});
    void animation.finished.then(finish, finish);
  }, [calOpen, open, selectedDate, today]);

  const selectDate = (date: string) => changeCalendar(false, date);

  const showCurrentTab = () => {
    calendarTransition.current?.animation.skipTransition();
    calendarTransition.current = null;
    setCalendarMotionDate(null);
    setCalOpen(false);
    setTab("current");
  };

  useEffect(() => {
    const controller = new AbortController();
    const refresh = async () => {
      try {
        const response = await fetch("/api/expanse-stats", { cache: "no-store", signal: controller.signal });
        if (response.ok) setReport(await response.json() as LocalStatsReport);
      } catch {
        // Keep the last report while the local preview server is restarting.
      }
    };
    void refresh();
    const t = setInterval(() => {
      setNow(new Date());
      void refresh();
    }, 15000);
    return () => {
      clearInterval(t);
      controller.abort();
    };
  }, []);

  useEffect(() => {
    const down = (e: MouseEvent) => {
      if (wrap.current && !wrap.current.contains(e.target as Node)) {
        calendarTransition.current?.animation.skipTransition();
        setOpen(false);
        setMenu(false);
      }
    };
    const key = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      if (calendarTransition.current?.open ?? calendarVisible) {
        if (menu) setMenu(false);
        else changeCalendar(false);
        return;
      }
      if (state.mode === "break") return dispatch({ type: "skip" });
      if (menu) return setMenu(false);
      setOpen(false);
    };
    document.addEventListener("mousedown", down);
    document.addEventListener("keydown", key);
    return () => {
      document.removeEventListener("mousedown", down);
      document.removeEventListener("keydown", key);
    };
  }, [calendarVisible, changeCalendar, menu, state.mode, dispatch]);

  const trayText =
    state.mode === "break"
      ? `休息中 ${state.breakRemain}s`
      : state.mode === "paused"
      ? "已暂停"
      : state.remaining < 60
      ? `0:${String(state.remaining).padStart(2, "0")}`
      : `${Math.ceil(state.remaining / 60)}m`;

  const dateStr = `${now.getMonth() + 1}月${now.getDate()}日 周${"日一二三四五六"[now.getDay()]}  ${String(now.getHours()).padStart(2, "0")}:${String(now.getMinutes()).padStart(2, "0")}`;

  const menuItems = [
    { icon: <SlidersIcon size={16} />, text: "设置…", kbd: "⌘,", act: () => notify("打开设置窗口（演示）") },
    { icon: <BellIcon size={16} />, text: "姿势 / 眨眼提醒", act: () => notify("已触发姿势提醒（演示）") },
    { icon: <TimerIcon size={16} />, text: state.focus.on ? "结束专注会话" : "开始专注会话", act: () => dispatch({ type: "toggleFocus" }) },
    { icon: <MoonIcon size={16} />, text: "夜间滤镜", act: () => notify("夜间滤镜已开启（演示）") },
    { icon: <RefreshIcon size={16} />, text: "检查更新", act: () => notify("已是最新版本 ✓") },
    { sep: true },
    { icon: <PowerIcon size={16} />, text: "退出 Expanse", kbd: "⌘Q", act: () => setOpen(false) },
  ] as any[];

  return (
    <div className="stage" data-theme={theme}>
      {/* ---------- 桌面背景 & 菜单栏 ---------- */}
      <div className="wallpaper" />

      <header className="menubar">
        <div className="mb-left">
          <b></b>
          <b>Finder</b>
          <span>文件</span>
          <span>编辑</span>
          <span>显示</span>
          <span>前往</span>
        </div>

        <div className="mb-right">
          <WifiIcon size={17} />
          <span className="batt">
            80% <BatteryIcon size={22} />
          </span>

          <div className="tray-wrap" ref={wrap}>
            <button
              className={`tray-btn ${state.mode}`}
              onClick={() => {
                setOpen((o) => !o);
                setMenu(false);
              }}
              aria-haspopup="dialog"
              aria-expanded={open}
            >
              <TrayIcon />
              <span>{trayText}</span>
            </button>

            {/* ---------- 托盘弹出面板 ---------- */}
            <div
              className={`pop ${open ? "open" : ""}`}
              role="dialog"
              aria-label="Expanse 托盘面板"
              data-tab={tab}
              data-calendar={calendarVisible}
              data-calendar-motion={calendarMotionDate !== null || undefined}
              data-focus={state.focus.on && tab === "current"}
              data-mode={state.mode}
              style={tab === "current" ? {
                "--countdown-diameter": `${countdownFit.diameter}px`,
                "--countdown-content-scale": countdownFit.scale,
              } as CSSProperties : undefined}
            >
              <div className="pop-glow" />

              <div className="pop-head">
                <div className="slot l">
                  {tab === "stats" && (
                    <button className="icon-btn" aria-label={calendarVisible ? "返回统计" : "选择日期"} onClick={() => changeCalendar(!(calendarTransition.current?.open ?? calOpen))}>
                      {calendarVisible ? <ArrowLeft size={20} /> : <CalendarIcon size={20} />}
                    </button>
                  )}
                </div>

                <div className="seg" data-active={tab} role="tablist">
                  <i className="thumb" />
                  <button role="tab" aria-selected={tab === "current"} onClick={showCurrentTab}>当前</button>
                  <button role="tab" aria-selected={tab === "stats"} onClick={() => setTab("stats")}>统计</button>
                </div>

                <div className="slot r">
                  <button className={`icon-btn ${menu ? "on" : ""}`} aria-label="更多" onClick={() => setMenu((m) => !m)}>
                    <GearIcon size={22} />
                  </button>
                  {menu && (
                    <div className="menu" role="menu">
                      {menuItems.map((m, i) =>
                        m.sep ? (
                          <hr key={i} />
                        ) : (
                          <button
                            key={i}
                            role="menuitem"
                            onClick={() => {
                              m.act();
                              setMenu(false);
                            }}
                          >
                            {m.icon}
                            <span>{m.text}</span>
                            {m.kbd && <kbd>{m.kbd}</kbd>}
                          </button>
                        )
                      )}
                    </div>
                  )}
                </div>
              </div>

              <div className="pop-body">
                {tab === "current" ? (
                  <CurrentTab s={state} dispatch={dispatch} open={open} score={todayScore.enough ? todayScore.score : null} setCountdownFit={setCountdownFit} />
                ) : calendarVisible ? (
                  <MonthCalendar selectedDate={selectedDate} motionDate={calendarMotionDate} today={today} getDay={getDay} onSelect={selectDate} />
                ) : (
                  <StatsTab selectedDate={selectedDate} today={today} onSelect={selectDate} report={report} />
                )}
              </div>

              {state.toast && state.toast.kind !== "resume" && (
                <div className="toast" key={state.toast.id}>
                  <CheckIcon size={14} />
                  {state.toast.text}
                </div>
              )}
            </div>
          </div>

          <span className="clock">{dateStr}</span>
        </div>
      </header>

      {/* ---------- 背景里的“窗口”，用来体现毛玻璃通透感 ---------- */}
      <div className="fake-win" aria-hidden="true">
        <div className="fw-bar"><i /><i /><i /><span /></div>
        <div className="fw-body">
          <h2>我能帮你做些什么？</h2>
          <p /><p /><p className="short" />
          <div className="fw-cards"><i /><i /><i /></div>
        </div>
      </div>

      {/* ---------- 设计说明 ---------- */}
      <aside className="notes">
        <div className="notes-tag"><LogoIcon size={16} /> Expanse · Tray Popover</div>
        <h1>托盘面板<br />UI / UX 设计稿</h1>
        <p className="lead">灵感来自 LookAway 的毛玻璃卡片，换上 Expanse 的「看远方」气质：青色代表休息，琥珀色代表屏幕时间。</p>
        <ul>
          <li><b>一眼可见</b>菜单栏倒计时 + 环形进度，不点开也知道还剩多久。</li>
          <li><b>一键可达</b>开始休息 / +1 / +5 / +15 分钟，暂停、跳过、专注会话触手可及。</li>
          <li><b>状态即界面</b>运行、暂停、休息中、专注会话，配色与文案随之变化。</li>
          <li><b>渐进披露</b>统计页：评分 → 休息 → 屏幕 → 周对比 → 热力图。</li>
        </ul>
        <div className="try">
          试试看：点击菜单栏图标开关面板 · 点「统计」切换 · 点 <GearIcon size={13} /> 打开菜单 · <kbd>Esc</kbd> 跳过休息
        </div>
      </aside>

      <div className="dock">
        <button onClick={() => setOpen(true)}>显示面板</button>
        <button
          onClick={() => {
            setOpen(true);
            showCurrentTab();
            dispatch({ type: "ff" });
          }}
        >
          快进到休息前 5 秒
        </button>
        <button onClick={() => dispatch({ type: "reset" })}>重置</button>
        <button className="theme" onClick={() => setTheme((t) => (t === "dark" ? "light" : "dark"))} aria-label="切换主题">
          {theme === "dark" ? <SunIcon size={16} /> : <MoonIcon size={16} />}
          {theme === "dark" ? "浅色" : "深色"}
        </button>
      </div>
    </div>
  );
}
