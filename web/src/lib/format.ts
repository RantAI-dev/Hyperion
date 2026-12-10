// Formatting for numbers people compare: rates, money, durations, instants.

const percent = new Intl.NumberFormat("en", { style: "percent", maximumFractionDigits: 1 });

export function pct(value: number | null | undefined): string {
  return value === null || value === undefined ? "—" : percent.format(value);
}

/** A signed delta in percentage points: +4.2 pp. */
export function pp(delta: number | null | undefined): string {
  if (delta === null || delta === undefined) return "—";
  const points = delta * 100;
  if (Math.abs(points) < 0.05) return "±0 pp";
  return `${points > 0 ? "+" : "−"}${Math.abs(points).toFixed(1)} pp`;
}

export function direction(
  delta: number | null | undefined,
  epsilon = 0.0005,
): "up" | "down" | "flat" {
  if (delta === null || delta === undefined || Math.abs(delta) < epsilon) return "flat";
  return delta > 0 ? "up" : "down";
}

/** Micro-USD to dollars, with enough precision for fractions of a cent. */
export function usd(micro: number | null | undefined): string {
  if (micro === null || micro === undefined) return "—";
  const dollars = micro / 1_000_000;
  if (dollars === 0) return "$0";
  if (Math.abs(dollars) < 0.01) return `$${dollars.toFixed(4)}`;
  if (Math.abs(dollars) < 100) return `$${dollars.toFixed(2)}`;
  return `$${Math.round(dollars).toLocaleString("en")}`;
}

/**
 * A summed cost. `null` is an unknown price, never zero; a partial sum left out an unpriced
 * model, so it is a lower bound and says so.
 */
export function cost(micro: number | null | undefined, isPartial = false): string {
  if (micro === null || micro === undefined) return "—";
  return isPartial ? `at least ${usd(micro)}` : usd(micro);
}

export function ms(value: number | null | undefined): string {
  if (value === null || value === undefined) return "—";
  if (value < 1000) return `${Math.round(value)} ms`;
  if (value < 60_000) return `${(value / 1000).toFixed(value < 10_000 ? 2 : 1)} s`;
  return `${Math.floor(value / 60_000)} m ${Math.round((value % 60_000) / 1000)} s`;
}

/** A window length in whole units: "15 minutes", "1 hour", "1 day", "90 minutes". */
export function span(minutes: number): string {
  const unit = (n: number, word: string) => `${n} ${word}${n === 1 ? "" : "s"}`;
  if (minutes > 0 && minutes % 1440 === 0) return unit(minutes / 1440, "day");
  if (minutes > 0 && minutes % 60 === 0) return unit(minutes / 60, "hour");
  return unit(minutes, "minute");
}

export function count(value: number | null | undefined): string {
  return value === null || value === undefined ? "—" : value.toLocaleString("en");
}

const relative = new Intl.RelativeTimeFormat("en", { numeric: "auto" });
const absolute = new Intl.DateTimeFormat("en", {
  year: "numeric",
  month: "short",
  day: "numeric",
  hour: "2-digit",
  minute: "2-digit",
});

export function ago(instant: string | null | undefined, now = Date.now()): string {
  if (!instant) return "—";
  const seconds = Math.round((new Date(instant).getTime() - now) / 1000);
  const abs = Math.abs(seconds);
  if (abs < 45) return "just now";
  if (abs < 3600) return relative.format(Math.round(seconds / 60), "minute");
  if (abs < 86_400) return relative.format(Math.round(seconds / 3600), "hour");
  if (abs < 86_400 * 30) return relative.format(Math.round(seconds / 86_400), "day");
  return absolute.format(new Date(instant));
}

export function when(instant: string | null | undefined): string {
  return instant ? absolute.format(new Date(instant)) : "—";
}

export function truncate(text: string | null | undefined, max = 120): string {
  if (!text) return "";
  return text.length <= max ? text : `${text.slice(0, max - 1)}…`;
}

/** A resource key from a display name: lower kebab-case ASCII, accents folded, at most 64 characters. */
export function slug(text: string): string {
  return text
    .toLowerCase()
    .normalize("NFKD")
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "")
    .slice(0, 64);
}
