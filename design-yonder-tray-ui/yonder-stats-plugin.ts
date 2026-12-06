import { readFile } from "node:fs/promises";
import type { IncomingMessage } from "node:http";
import { homedir } from "node:os";
import { join } from "node:path";
import type { Connect, Plugin } from "vite";

// Matches app/src-tauri/tauri.conf.json.
const profile = join(homedir(), "Library", "Application Support", "io.github.dump-hack.yonder-lan-sync");
const dayKey = /^\d{4}-\d{2}-\d{2}$/;
const groupId = /^[\da-f]{8}-[\da-f]{4}-[\da-f]{4}-[\da-f]{4}-[\da-f]{12}$/;
const dayFields = [
  "screen_secs", "rest_secs", "breaks_taken", "breaks_skipped", "natural_breaks", "longest_stretch_secs",
] as const;

type Day = Partial<Record<(typeof dayFields)[number], number>>;

const isRecord = (value: unknown): value is Record<string, unknown> =>
  value !== null && typeof value === "object" && !Array.isArray(value);

const asRecord = (value: unknown) => isRecord(value) ? value : {};

async function readProfileFile(file: string): Promise<Record<string, unknown>> {
  try {
    return asRecord(JSON.parse(await readFile(join(profile, file), "utf8")));
  } catch {
    return {};
  }
}

function sharedReportDay(timeZone: unknown, cachedDay: unknown) {
  if (typeof timeZone === "string" && timeZone) {
    try {
      const parts = new Intl.DateTimeFormat("en-US", {
        timeZone, year: "numeric", month: "2-digit", day: "2-digit",
      }).formatToParts();
      const { year, month, day } = Object.fromEntries(parts.map(({ type, value }) => [type, value]));
      return `${year}-${month}-${day}`;
    } catch {
      // An unavailable time zone can still have a usable day in the cache.
    }
  }
  return typeof cachedDay === "string" && dayKey.test(cachedDay) ? cachedDay : undefined;
}

async function readSharedHistory() {
  const membership = await readProfileFile(join("lan", "profile.json"));
  const group = typeof membership.group === "string" ? membership.group.toLowerCase() : "";
  if (membership.role !== "client" || !groupId.test(group)) return;

  const history = await readProfileFile(join("lan-groups", group, "history-v1.json"));
  const stats = asRecord(history.stats);
  if (history.group_id !== group || !isRecord(stats.days)) return;
  return { stats, reportDay: sharedReportDay(history.time_zone, history.report_day) };
}

async function readStats() {
  const [shared, settings] = await Promise.all([readSharedHistory(), readProfileFile("settings.json")]);
  const stats = shared?.stats ?? await readProfileFile("stats.json");
  const days: Record<string, Day> = {};
  for (const [date, entry] of Object.entries(asRecord(stats.days))) {
    if (!dayKey.test(date)) continue;
    const source = asRecord(entry);
    const day: Day = {};
    for (const field of dayFields) {
      const value = source[field];
      if (typeof value === "number" && Number.isSafeInteger(value) && value >= 0) day[field] = value;
    }
    days[date] = day;
  }
  const minutes = settings.work_mins;
  const workMins = typeof minutes === "number" && Number.isSafeInteger(minutes) && minutes > 0 ? minutes : 20;
  return { workMins, days, scope: shared ? "shared" : "local", reportDay: shared?.reportDay };
}

function isLocalRequest(req: IncomingMessage) {
  const localAddresses = ["127.0.0.1", "::1", "::ffff:127.0.0.1"];
  if (!localAddresses.includes(req.socket.remoteAddress ?? "")) return false;
  const host = req.headers.host?.toLowerCase() ?? "";
  if (!/^(?:127\.0\.0\.1|localhost|\[::1\])(?::\d+)?$/.test(host)) return false;

  const site = req.headers["sec-fetch-site"];
  if (site && site !== "same-origin" && site !== "none") return false;
  const origin = req.headers.origin;
  return origin === undefined || origin === `http://${host}`;
}

const serveStats: Connect.NextHandleFunction = async (req, res, next) => {
  if (req.url?.split("?", 1)[0] !== "/api/yonder-stats") return next();
  res.setHeader("Cache-Control", "no-store");
  if (!isLocalRequest(req)) {
    res.statusCode = 403;
    return res.end();
  }
  if (req.method !== "GET") {
    res.statusCode = 405;
    res.setHeader("Allow", "GET");
    return res.end();
  }
  res.setHeader("Content-Type", "application/json; charset=utf-8");
  res.setHeader("Cross-Origin-Resource-Policy", "same-origin");
  res.end(JSON.stringify(await readStats()));
};

export function yonderStatsPlugin(): Plugin {
  return {
    name: "yonder-local-stats",
    configureServer(server) {
      server.middlewares.use(serveStats);
    },
    configurePreviewServer(server) {
      server.middlewares.use(serveStats);
    },
  };
}
