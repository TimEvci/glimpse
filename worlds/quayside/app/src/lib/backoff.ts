export type BackoffOptions = { baseMs: number; factor: number; capMs: number };

export const DEFAULT_BACKOFF: BackoffOptions = { baseMs: 1_000, factor: 2, capMs: 3_600_000 };

export function backoffDelayMs(attempt: number, opts: BackoffOptions = DEFAULT_BACKOFF): number {
  if (!Number.isInteger(attempt) || attempt < 1) throw new Error(`attempt must be a positive integer, got ${attempt}`);
  const raw = opts.baseMs * Math.pow(opts.factor, attempt - 1);
  return Math.min(opts.capMs, raw);
}

export function backoffSchedule(attempts: number, opts: BackoffOptions = DEFAULT_BACKOFF): number[] {
  return Array.from({ length: attempts }, (_, i) => backoffDelayMs(i + 1, opts));
}
