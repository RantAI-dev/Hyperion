// Every string a component shows. Indonesian is a first-class locale, not a fallback; a new
// string is added to both tables or the type check fails.

const en = {
  loading: "Loading…",
  retry: "Try again",
  errorUnauthenticated: "This view's sign-in has expired. Reload the page to continue.",
  errorForbidden: "This view is not allowed for your account.",
  errorNotFound: "Nothing to show here. It may have been removed.",
  errorGeneric: "Could not load this view.",
  qualityTitle: "Quality by version",
  qualityEmpty: "No version has been tested yet. Results appear here after the first run.",
  qualityChartLabel: "Pass rate across {count} versions. Latest: {latest}.",
  passRate: "Pass rate",
  interval: "95% interval",
  change: "Change",
  casesChanged: "Cases that changed",
  cost: "Cost per run",
  latency: "p95 latency",
  published: "Published",
  version: "Version",
  gate: "Gate",
  gatePassed: "Passed",
  gateFailed: "Failed",
  gateNone: "No gate",
  running: "Running",
  worse: "{count} worse",
  better: "{count} better",
  openRun: "Show changes",
  runTitle: "What changed",
  runEmpty: "This run has no earlier run to compare with.",
  runPending: "This run is still going. Changes appear when it finishes.",
  caseKey: "Case",
  before: "Before",
  after: "After",
  gotWorse: "Got worse",
  gotBetter: "Got better",
  added: "New",
  removed: "Removed",
  unchangedCount: "{count} cases unchanged",
  traceTitle: "Steps",
  traceEmpty: "This trace has no steps.",
  input: "Input",
  output: "Output",
  stepError: "Failed",
  feedbackQuestion: "Was this answer helpful?",
  feedbackYes: "Yes",
  feedbackNo: "No",
  feedbackComment: "What went wrong? (optional)",
  feedbackSend: "Send",
  feedbackThanks: "Thanks, your feedback was sent.",
  feedbackNotAllowed: "Feedback is turned off for this view.",
} as const;

export type MessageKey = keyof typeof en;

const id: Record<MessageKey, string> = {
  loading: "Memuat…",
  retry: "Coba lagi",
  errorUnauthenticated: "Sesi tampilan ini sudah habis. Muat ulang halaman untuk melanjutkan.",
  errorForbidden: "Tampilan ini tidak diizinkan untuk akun Anda.",
  errorNotFound: "Tidak ada yang bisa ditampilkan. Mungkin sudah dihapus.",
  errorGeneric: "Tampilan ini gagal dimuat.",
  qualityTitle: "Kualitas per versi",
  qualityEmpty: "Belum ada versi yang diuji. Hasil muncul di sini setelah pengujian pertama.",
  qualityChartLabel: "Tingkat lulus pada {count} versi. Terbaru: {latest}.",
  passRate: "Tingkat lulus",
  interval: "Interval 95%",
  change: "Perubahan",
  casesChanged: "Kasus yang berubah",
  cost: "Biaya per uji",
  latency: "Latensi p95",
  published: "Dirilis",
  version: "Versi",
  gate: "Gerbang",
  gatePassed: "Lolos",
  gateFailed: "Gagal",
  gateNone: "Tanpa gerbang",
  running: "Berjalan",
  worse: "{count} memburuk",
  better: "{count} membaik",
  openRun: "Lihat perubahan",
  runTitle: "Apa yang berubah",
  runEmpty: "Belum ada pengujian sebelumnya untuk dibandingkan.",
  runPending: "Pengujian masih berjalan. Perubahan muncul setelah selesai.",
  caseKey: "Kasus",
  before: "Sebelum",
  after: "Sesudah",
  gotWorse: "Memburuk",
  gotBetter: "Membaik",
  added: "Baru",
  removed: "Dihapus",
  unchangedCount: "{count} kasus tidak berubah",
  traceTitle: "Langkah",
  traceEmpty: "Jejak ini tidak punya langkah.",
  input: "Masukan",
  output: "Keluaran",
  stepError: "Gagal",
  feedbackQuestion: "Apakah jawaban ini membantu?",
  feedbackYes: "Ya",
  feedbackNo: "Tidak",
  feedbackComment: "Apa yang kurang tepat? (opsional)",
  feedbackSend: "Kirim",
  feedbackThanks: "Terima kasih, masukan Anda sudah terkirim.",
  feedbackNotAllowed: "Masukan dimatikan untuk tampilan ini.",
};

const tables: Record<string, Record<MessageKey, string>> = { en, id };

/** The supported locale closest to `locale`: "id-ID" → "id", anything unknown → "en". */
export function resolveLocale(locale: string | null | undefined): "en" | "id" {
  const base = (locale ?? "").toLowerCase().split(/[-_]/)[0];
  return base === "id" || base === "in" ? "id" : "en";
}

export function t(
  locale: string,
  key: MessageKey,
  vars: Record<string, string | number> = {},
): string {
  const table = tables[resolveLocale(locale)] ?? en;
  return table[key].replace(/\{(\w+)\}/g, (match, name: string) =>
    name in vars ? String(vars[name]) : match,
  );
}
