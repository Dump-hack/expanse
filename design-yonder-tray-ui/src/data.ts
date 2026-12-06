export type LocalDay = {
  screen_secs?: number;
  rest_secs?: number;
  breaks_taken?: number;
  breaks_skipped?: number;
  natural_breaks?: number;
  longest_stretch_secs?: number;
};

export type LocalStatsReport = {
  workMins: number;
  days: Record<string, LocalDay>;
  reportDay?: string;
};

export const EMPTY_REPORT: LocalStatsReport = { workMins: 20, days: {} };

export function dateKey(date: Date) {
  const year = String(date.getFullYear()).padStart(4, "0");
  const month = String(date.getMonth() + 1).padStart(2, "0");
  const day = String(date.getDate()).padStart(2, "0");
  return `${year}-${month}-${day}`;
}

export function shiftDate(iso: string, days: number) {
  const date = new Date(`${iso}T00:00:00Z`);
  date.setUTCDate(date.getUTCDate() + days);
  return date.toISOString().slice(0, 10);
}

export function dayScore(day: LocalDay | undefined, workMins: number) {
  if (!day?.screen_secs) {
    return { enough: false, score: 0, screenScore: 0, breakScore: 0 };
  }

  // Same score as the desktop app. The inner arc shows adherence before deductions.
  const interval = Number.isFinite(workMins) && workMins > 0 ? workMins : EMPTY_REPORT.workMins;
  const expected = Math.max(1, Math.floor(day.screen_secs / (interval * 60)));
  const adherence = Math.min(1, ((day.breaks_taken ?? 0) + (day.natural_breaks ?? 0)) / expected);
  const skipPenalty = Math.min(0.3, (day.breaks_skipped ?? 0) * 0.05);
  const score = Math.round(Math.max(0, adherence - skipPenalty) * 100);
  return { enough: true, score, screenScore: score, breakScore: adherence * 100 };
}

export function fmt(minutes: number) {
  if (minutes <= 0) return "-";
  const hours = Math.floor(minutes / 60);
  const remainder = Math.round(minutes % 60);
  if (hours && remainder) return `${hours}时${remainder}分`;
  if (hours) return `${hours}时`;
  return `${remainder}分`;
}

export function dateLabel(date: string, today: string) {
  if (date === today) return "今日屏幕评分";
  if (date === shiftDate(today, -1)) return "昨日屏幕评分";
  const day = new Date(`${date}T00:00:00Z`);
  return `${day.getUTCMonth() + 1}月${day.getUTCDate()}日 周${"日一二三四五六"[day.getUTCDay()]}`;
}

export function weekData({ days }: LocalStatsReport, today: string) {
  const todayIdx = (new Date(`${today}T00:00:00Z`).getUTCDay() + 6) % 7;
  const monday = shiftDate(today, -todayIdx);
  const cur = Array.from({ length: 7 }, (_, i) => i > todayIdx ? 0 : days[shiftDate(monday, i)]?.screen_secs ?? 0);
  const last = Array.from({ length: 7 }, (_, i) => days[shiftDate(monday, i - 7)]?.screen_secs ?? 0);
  const curSum = cur.reduce((a, b) => a + b, 0);
  const lastSum = last.slice(0, todayIdx + 1).reduce((a, b) => a + b, 0);
  return { cur, last, todayIdx, diff: lastSum > 0 ? Math.round((curSum - lastSum) / lastSum * 100) : null };
}

export function heatmap({ days, workMins }: LocalStatsReport, today: string) {
  const length = 22 * 7;
  const levels = new Map<string, number>();
  let current = 0;
  let best = 0;
  for (const date of Object.keys(days).sort()) {
    if (date > today) break;
    const { enough, breakScore } = dayScore(days[date], workMins);
    if (!enough) continue;
    if (breakScore >= 80) {
      current++;
      best = Math.max(best, current);
    } else if (date !== today) {
      current = 0;
    }
    const level = breakScore >= 100 ? 4 : breakScore >= 80 ? 3 : breakScore >= 40 ? 2 : 1;
    levels.set(date, level);
  }
  const cells = Array.from({ length }, (_, i) => levels.get(shiftDate(today, i - length + 1)) ?? 0);
  return { cells, current, best };
}
