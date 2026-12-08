import { useMemo, useRef } from "react";
import { ArrowDown, ArrowUp, BoltIcon, CalendarIcon, ChevronL, ChevronR, LeafIcon } from "./icons";
import { dateLabel, dayScore, fmt, heatmap, shiftDate, weekData, type LocalStatsReport } from "./data";
import { ScoreArcs } from "./ScoreArcs";

type Props = {
  selectedDate: string;
  today: string;
  onSelect: (date: string) => void;
  report: LocalStatsReport;
};

const weekdays = ["一", "二", "三", "四", "五", "六", "日"];

function duration(seconds = 0) {
  if (seconds === 0) return "—";
  return seconds < 60 ? `${seconds}秒` : fmt(Math.floor(seconds / 60));
}

export function StatsTab({ selectedDate, today, onSelect, report }: Props) {
  const day = report.days[selectedDate];
  const score = dayScore(day, report.workMins);
  const previous = dayScore(report.days[shiftDate(selectedDate, -1)], report.workMins);
  const delta = previous.enough ? score.score - previous.score : 0;
  const week = useMemo(() => weekData(report, today), [report, today]);
  const history = useMemo(() => heatmap(report, today), [report, today]);
  const maxScreenSecs = Math.max(1, ...week.cur, ...week.last);
  const scroll = useRef<HTMLDivElement>(null);

  const select = (date: string) => {
    onSelect(date);
    scroll.current?.scrollTo({ top: 0, behavior: "smooth" });
  };

  return (
    <section className="stats">
      <div className="datenav">
        <button aria-label="前一天" onClick={() => select(shiftDate(selectedDate, -1))}>
          <ChevronL size={18} />
        </button>
        <span className="date-text" key={selectedDate}>{dateLabel(selectedDate, today)}</span>
        <button
          aria-label="后一天"
          disabled={selectedDate === today}
          onClick={() => select(shiftDate(selectedDate, 1))}
        >
          <ChevronR size={18} />
        </button>
      </div>

      <div className="scroll" ref={scroll}>
        <ScoreArcs score={score.score} outer={score.screenScore} inner={score.breakScore} enough={score.enough} />

        {!score.enough ? (
          <div className="status muted">当天暂无屏幕评分</div>
        ) : (
          <>
            <div className="status">
              <span className="dot teal" />
              <span>休息达成率 {Math.round(score.breakScore)}%</span>
              {delta !== 0 && (
                <em className={delta > 0 ? "up" : "down"}>
                  {delta > 0 ? <ArrowUp size={10} /> : <ArrowDown size={10} />}
                  {Math.abs(delta)}
                </em>
              )}
            </div>

            <div className="panel teal">
              <header>
                <span className="app-ico teal sm"><LeafIcon size={16} /></span>
                <h3>休息统计</h3>
                <small className="c2">总计</small>
              </header>
              <div className="rows">
                <div className="t-row">
                  <span className="dot teal" /><span>Expanse 休息</span><b>{day?.breaks_taken ?? 0} 次</b>
                </div>
                <div className="t-row">
                  <span className="dot teal" /><span>自然休息</span><b>{day?.natural_breaks ?? 0} 次</b>
                </div>
                <div className="t-row">
                  <span className="dot teal" /><span>已跳过</span><b>{day?.breaks_skipped ?? 0} 次</b>
                </div>
                {!!day?.rest_secs && (
                  <div className="t-row">
                    <span className="dot teal" /><span>记录的休息时长</span><b>{duration(day.rest_secs)}</b>
                  </div>
                )}
              </div>
            </div>

            <div className="panel amber">
              <header>
                <span className="app-ico amber sm"><BoltIcon size={16} /></span>
                <h3>屏幕使用时间统计</h3>
                <small className="c2">时长</small>
              </header>
              <div className="rows">
                <div className="t-row s">
                  <span className="dot amber" /><span>总屏幕使用时间</span><b>{duration(day?.screen_secs)}</b>
                </div>
                <div className="t-row s">
                  <span className="dot amber" /><span>最长连续使用</span><b>{duration(day?.longest_stretch_secs)}</b>
                </div>
              </div>
            </div>

            <div className="panel plain">
              <header>
                <span className="app-ico blue sm"><CalendarIcon size={16} /></span>
                <h3>本周 vs 上周</h3>
                {week.diff !== null && (
                  <small className={`c2 ${week.diff <= 0 ? "good" : "bad"}`}>
                    {week.diff < 0 ? "▼ " : week.diff > 0 ? "▲ " : ""}{Math.abs(week.diff)}%
                  </small>
                )}
              </header>
              <div className="week">
                {weekdays.map((weekday, i) => (
                  <div className={`wcol ${i === week.todayIdx ? "today" : ""}`} key={weekday}>
                    <div className="wbars" title={`本周 ${duration(week.cur[i])} · 上周 ${duration(week.last[i])}`}>
                      <i className="last" style={{ height: `${(week.last[i] / maxScreenSecs) * 100}%`, visibility: week.last[i] ? undefined : "hidden" }} />
                      <i className="week-current" style={{ height: `${(week.cur[i] / maxScreenSecs) * 100}%`, visibility: week.cur[i] ? undefined : "hidden" }} />
                    </div>
                    <small>{weekday}</small>
                  </div>
                ))}
              </div>
              <div className="legend"><span><i className="week-current" />本周</span><span><i className="last" />上周</span></div>
            </div>

            <div className="panel plain">
              <header>
                <span className="app-ico violet sm">🔥</span>
                <h3>连续达成</h3>
                <small className="c2">当前 {history.current} 天 · 最佳 {history.best} 天</small>
              </header>
              <div className="heat">
                {history.cells.map((level, i) => (
                  <i key={i} data-v={level} />
                ))}
              </div>
              <div className="legend end"><span>少</span><i className="h0" /><i className="h1" /><i className="h2" /><i className="h3" /><i className="h4" /><span>多</span></div>
            </div>
          </>
        )}
      </div>

      {selectedDate !== today && (
        <button className="back-today" onClick={() => select(today)}>回到今天</button>
      )}
    </section>
  );
}
