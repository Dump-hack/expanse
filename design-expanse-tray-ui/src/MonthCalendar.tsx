import { useState } from "react";
import { ChevronL, ChevronR } from "./icons";
import { ScoreArcs } from "./ScoreArcs";
import "./month-calendar.css";

type DayScore = {
  enough: boolean;
  score: number;
  screenScore: number;
  breakScore: number;
};

type Props = {
  selectedDate: string;
  motionDate: string | null;
  today: string;
  getDay: (isoDate: string) => DayScore;
  onSelect: (isoDate: string) => void;
};

const weekdays = ["日", "一", "二", "三", "四", "五", "六"];
const dateLabel = new Intl.DateTimeFormat("zh-CN", { dateStyle: "full", timeZone: "UTC" });
const unavailable: DayScore = { enough: false, score: 0, screenScore: 0, breakScore: 0 };

function monthDate(month: string, day = 1) {
  const date = new Date(`${month}-01T00:00:00Z`);
  date.setUTCDate(day);
  return date;
}

function monthAtOffset(month: string, offset: number) {
  const date = monthDate(month);
  date.setUTCMonth(date.getUTCMonth() + offset);
  return date.toISOString().slice(0, 7);
}

export function MonthCalendar({ selectedDate, motionDate, today, getDay, onSelect }: Props) {
  const [month, setMonth] = useState(() => selectedDate.slice(0, 7));
  const firstDay = monthDate(month);
  const leadingDays = firstDay.getUTCDay();
  const monthLength = monthDate(monthAtOffset(month, 1), 0).getUTCDate();
  const cellCount = Math.ceil((leadingDays + monthLength) / 7) * 7;
  const cells = Array.from({ length: cellCount }, (_, index) => monthDate(month, index - leadingDays + 1));

  return (
    <section className="month-calendar" aria-label="屏幕评分日历">
      <div className="month-calendar__nav">
        <button type="button" aria-label="上个月" onClick={() => setMonth(monthAtOffset(month, -1))}>
          <ChevronL size={20} />
        </button>
        <h2 aria-live="polite">{firstDay.getUTCFullYear()}年{firstDay.getUTCMonth() + 1}月</h2>
        <button type="button" aria-label="下个月" onClick={() => setMonth(monthAtOffset(month, 1))} disabled={month >= today.slice(0, 7)}>
          <ChevronR size={20} />
        </button>
      </div>

      <div className="month-calendar__weekdays" aria-hidden="true">
        {weekdays.map((weekday) => <span key={weekday}>{weekday}</span>)}
      </div>

      <div className="month-calendar__days">
        {cells.map((date) => {
          const iso = date.toISOString().slice(0, 10);
          const future = iso > today;
          const day = future ? unavailable : getDay(iso);
          const scoreLabel = day.enough ? `屏幕评分 ${day.score}` : "暂无屏幕评分";

          return (
            <button
              key={iso}
              type="button"
              className="month-calendar__day"
              aria-label={`${dateLabel.format(date)}，${scoreLabel}`}
              aria-current={iso === today ? "date" : undefined}
              aria-pressed={iso === selectedDate}
              data-motion-target={iso === motionDate || undefined}
              data-outside={!iso.startsWith(month)}
              data-empty={!day.enough}
              disabled={future}
              onClick={() => onSelect(iso)}
            >
              <span className="month-calendar__date">{date.getUTCDate()}</span>
              <ScoreArcs score={day.score} outer={day.screenScore} inner={day.breakScore} enough={day.enough} compact />
            </button>
          );
        })}
      </div>
    </section>
  );
}
