// Number and time formats for the components. Every function takes the element's locale so an
// Indonesian host shows "91,3%" and "2 hari yang lalu" without any work of its own.

const DASH = "—";

export function pct(value: number | null | undefined, locale: string): string {
  if (value === null || value === undefined || !Number.isFinite(value)) return DASH;
  return new Intl.NumberFormat(locale, { style: "percent", maximumFractionDigits: 1 }).format(
    value,
  );
}

/** A change in pass rate, in percentage points, always signed: "+3.0 pp", "−11.0 pp". */
export function pp(delta: number | null | undefined, locale: string): string {
  if (delta === null || delta === undefined || !Number.isFinite(delta)) return DASH;
  const points = delta * 100;
  const text = new Intl.NumberFormat(locale, {
    minimumFractionDigits: 1,
    maximumFractionDigits: 1,
    signDisplay: "exceptZero",
  }).format(Math.abs(points) < 0.05 ? 0 : points);
  return `${text.replace("-", "−")} pp`;
}

export function usd(micro: number | null | undefined, locale: string): string {
  if (micro === null || micro === undefined || !Number.isFinite(micro)) return DASH;
  const dollars = micro / 1_000_000;
  return new Intl.NumberFormat(locale, {
    style: "currency",
    currency: "USD",
    minimumFractionDigits: 2,
    maximumFractionDigits: dollars !== 0 && Math.abs(dollars) < 0.01 ? 4 : 2,
  }).format(dollars);
}

export function duration(msValue: number | null | undefined, locale: string): string {
  if (msValue === null || msValue === undefined || !Number.isFinite(msValue)) return DASH;
  if (msValue < 1000) {
    return `${new Intl.NumberFormat(locale, { maximumFractionDigits: 0 }).format(msValue)} ms`;
  }
  const seconds = msValue / 1000;
  return `${new Intl.NumberFormat(locale, { maximumFractionDigits: seconds < 10 ? 2 : 1 }).format(seconds)} s`;
}

const UNITS: [Intl.RelativeTimeFormatUnit, number][] = [
  ["year", 31_536_000],
  ["month", 2_592_000],
  ["week", 604_800],
  ["day", 86_400],
  ["hour", 3_600],
  ["minute", 60],
];

export function ago(instant: string | null | undefined, locale: string, now = Date.now()): string {
  if (!instant) return DASH;
  const then = Date.parse(instant);
  if (Number.isNaN(then)) return DASH;
  const seconds = Math.round((then - now) / 1000);
  const rtf = new Intl.RelativeTimeFormat(locale, { numeric: "auto" });
  for (const [unit, size] of UNITS) {
    if (Math.abs(seconds) >= size) return rtf.format(Math.trunc(seconds / size), unit);
  }
  return rtf.format(0, "minute");
}
