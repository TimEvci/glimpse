const MIN = 60_000;
const HOUR = 60 * MIN;
const DAY = 24 * HOUR;

function plural(n: number, unit: string): string {
  return `${n} ${unit}${n === 1 ? "" : "s"}`;
}

export function formatRelative(then: Date | number, now: Date | number): string {
  const diff = Number(now) - Number(then);
  const future = diff < 0;
  const abs = Math.abs(diff);
  let text: string;
  if (abs < 45_000) return "just now";
  if (abs < 90_000) text = "1 minute";
  else if (abs < 45 * MIN) text = plural(Math.round(abs / MIN), "minute");
  else if (abs < 90 * MIN) text = "1 hour";
  else if (abs < 22 * HOUR) text = plural(Math.round(abs / HOUR), "hour");
  else if (abs < 36 * HOUR) text = "1 day";
  else if (abs < 26 * DAY) text = plural(Math.round(abs / DAY), "day");
  else if (abs < 320 * DAY) text = plural(Math.max(1, Math.round(abs / (30 * DAY))), "month");
  else text = plural(Math.max(1, Math.round(abs / (365 * DAY))), "year");
  return future ? `in ${text}` : `${text} ago`;
}

export function nextRefreshDelayMs(then: Date | number, now: Date | number): number {
  const abs = Math.abs(Number(now) - Number(then));
  if (abs < HOUR) return 15_000;
  if (abs < DAY) return 5 * MIN;
  return HOUR;
}
