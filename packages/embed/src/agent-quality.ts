import { css, html, nothing, svg } from "lit";
import { HyperionElement, Loader } from "./base";
import { ago, duration, pct, pp, usd } from "./format";
import { type Column, columnsFor, plot, suiteKeys } from "./quality";
import type { Target, VersionQuality } from "./types";

const HEIGHT = 140;
// Drawn at the element's real width so text and marks keep their size on any host layout.
const FALLBACK_WIDTH = 540;

/**
 * `<hyperion-agent-quality agent="…">`: pass rate by published version for one agent, with the
 * selected version's numbers under the chart. Fires `hyperion-open-run` with `{ runId }` when the
 * viewer asks what changed, so the host can open `<hyperion-run-diff>` wherever it likes.
 */
export class HyperionAgentQuality extends HyperionElement {
  static override properties = {
    ...HyperionElement.properties,
    agent: {},
    suite: {},
    limit: { type: Number },
    selected: { state: true },
    chartWidth: { state: true },
  };

  static override styles = [
    ...HyperionElement.styles,
    css`
      .head {
        display: flex;
        flex-wrap: wrap;
        align-items: baseline;
        justify-content: space-between;
        gap: 4px 16px;
        margin-bottom: 12px;
      }
      .head h2 {
        margin: 0;
      }
      .suites {
        display: flex;
        flex-wrap: wrap;
        gap: 4px;
      }
      .suites button[aria-pressed="true"] {
        border-color: var(--_accent);
        color: var(--_accent);
      }
      .chart {
        border: 1px solid var(--_line);
        border-radius: calc(var(--_radius) - 2px);
        overflow: hidden;
      }
      svg {
        display: block;
        width: 100%;
        height: auto;
        background: var(--_surface);
      }
      .grid {
        stroke: var(--_line);
      }
      .tick {
        fill: var(--_ink-2);
        font-size: 11px;
      }
      .versions {
        display: grid;
        border-top: 1px solid var(--_line);
        background: var(--_sunken);
      }
      .versions button {
        border: 0;
        border-left: 1px solid var(--_line);
        background: transparent;
        padding: 6px 2px;
        min-height: 36px;
        font-weight: 650;
        font-size: 0.93em;
      }
      .versions button:first-child {
        border-left: 0;
      }
      .versions button[aria-pressed="true"] {
        background: var(--_surface);
        box-shadow: inset 0 -2px 0 var(--_accent);
      }
      .detail {
        margin-top: 16px;
        display: grid;
        grid-template-columns: repeat(auto-fit, minmax(8.5rem, 1fr));
        gap: 12px 20px;
      }
      .detail dt {
        color: var(--_ink-2);
        font-size: 0.86em;
      }
      .detail dd {
        margin: 2px 0 0;
        font-weight: 600;
      }
      .detail-head {
        margin-top: 16px;
        display: flex;
        flex-wrap: wrap;
        align-items: center;
        justify-content: space-between;
        gap: 8px;
      }
      .detail-head p {
        margin: 0;
      }
    `,
  ];

  declare agent: string;
  declare suite: string;
  declare limit: number;
  declare selected: string | null;
  declare chartWidth: number;
  private readonly resize = new ResizeObserver(([entry]) => {
    // The panel's padding and border sit between the host's box and the chart.
    if (entry) this.chartWidth = Math.max(0, Math.round(entry.contentRect.width) - 36);
  });

  private readonly target = new Loader<Target>(
    this,
    () => (this.agentId ? [this.agentId] : null),
    (client, signal) => client.get<Target>(`/targets/${encodeURIComponent(this.agentId)}`, signal),
  );

  private readonly quality = new Loader<VersionQuality[]>(
    this,
    () => (this.agentId ? [this.agentId, this.limit] : null),
    async (client, signal) => {
      const body = await client.get<{ data: VersionQuality[] }>(
        `/targets/${encodeURIComponent(this.agentId)}/quality?limit=${this.limit}`,
        signal,
      );
      return body.data;
    },
  );

  constructor() {
    super();
    this.agent = "";
    this.suite = "";
    this.limit = 12;
    this.selected = null;
    this.chartWidth = 0;
  }

  override connectedCallback(): void {
    super.connectedCallback();
    this.resize.observe(this);
  }

  override disconnectedCallback(): void {
    this.resize.disconnect();
    super.disconnectedCallback();
  }

  private get agentId(): string {
    return this.agent || this.client?.target || "";
  }

  override render() {
    return html`<section class="panel" aria-labelledby="title">
      ${this.renderLoad(this.quality, (quality) => this.renderQuality(quality))}
    </section>`;
  }

  private renderQuality(quality: VersionQuality[]) {
    const name = this.target.state.status === "ready" ? this.target.state.data.name : "";
    const keys = suiteKeys(quality);
    const suite = keys.includes(this.suite) ? this.suite : (keys[0] ?? null);
    // Each version needs room for its "v12" label; older ones drop off on narrow hosts.
    const fit = Math.max(3, Math.floor((this.chartWidth || FALLBACK_WIDTH) / 44));
    const columns = columnsFor(quality, suite).slice(-fit);
    const head = html`<div class="head">
      <h2 id="title">${name || this.t("qualityTitle")}</h2>
      ${
        keys.length > 1
          ? html`<div class="suites" role="group" aria-label=${this.t("qualityTitle")}>
            ${keys.map(
              (key) => html`<button
                type="button"
                class="button"
                aria-pressed=${key === suite}
                @click=${() => {
                  this.suite = key;
                }}
              >
                ${key}
              </button>`,
            )}
          </div>`
          : nothing
      }
    </div>`;
    if (columns.length === 0) {
      return html`${head}
        <p class="state">${this.t("qualityEmpty")}</p>`;
    }
    const current = columns.find((c) => c.versionId === this.selected) ?? columns.at(-1);
    return html`${head}${this.renderChart(columns, current)}${current ? this.renderDetail(current) : nothing}`;
  }

  private renderChart(columns: Column[], current: Column | undefined) {
    const p = plot(columns, this.chartWidth || FALLBACK_WIDTH, HEIGHT);
    const step = p.width / columns.length;
    const latest = [...columns].reverse().find((c) => c.passRate !== null);
    const label = this.t("qualityChartLabel", {
      count: columns.length,
      latest: latest ? `v${latest.version} ${pct(latest.passRate, this.uiLocale)}` : "—",
    });
    return html`<div class="chart">
      <svg viewBox="0 0 ${p.width} ${p.height}" role="img" aria-label=${label}>
        ${p.ticks.map(
          (tick) => svg`<line class="grid" x1="0" x2=${p.width} y1=${tick.y} y2=${tick.y}
              stroke-dasharray=${tick.value === 0.5 ? "3 3" : "none"} />
            <text class="tick" x="4" y=${tick.value === 1 ? tick.y + 11 : tick.y - 3}>
              ${Math.round(tick.value * 100)}%
            </text>`,
        )}
        ${
          current
            ? svg`<rect x=${p.columnX(columns.indexOf(current)) - step / 2} y="0" width=${step}
              height=${p.height} fill="var(--_accent)" opacity="0.07" />`
            : nothing
        }
        ${p.path ? svg`<path d=${p.path} fill="none" stroke="var(--_accent)" stroke-width="1.5" />` : nothing}
        ${p.points.map((pt) => {
          const ink = pt.isWorse ? "var(--_bad)" : "var(--_accent)";
          return svg`${
            pt.low !== null && pt.high !== null
              ? svg`<line x1=${pt.x} x2=${pt.x} y1=${pt.high} y2=${pt.low} stroke=${ink} stroke-width="1.5" />`
              : nothing
          }${
            pt.isWorse
              ? svg`<path d="M${pt.x},${pt.y - 6} L${pt.x + 5.5},${pt.y + 4} L${pt.x - 5.5},${pt.y + 4} Z"
                  fill=${ink} stroke="var(--_surface)" stroke-width="1.2" />`
              : svg`<circle cx=${pt.x} cy=${pt.y} r="4.5" fill=${ink} stroke="var(--_surface)" stroke-width="1.5" />`
          }`;
        })}
      </svg>
      <div class="versions" style="grid-template-columns: repeat(${columns.length}, 1fr)">
        ${columns.map(
          (c) => html`<button
            type="button"
            aria-pressed=${c === current}
            title=${c.label || `v${c.version}`}
            @click=${() => {
              this.selected = c.versionId;
            }}
          >
            v${c.version}
          </button>`,
        )}
      </div>
    </div>`;
  }

  private renderDetail(c: Column) {
    const locale = this.uiLocale;
    const gate =
      c.gateIsPassed === null
        ? html`<span class="muted">${this.t("gateNone")}</span>`
        : c.gateIsPassed
          ? html`<span class="good">${this.t("gatePassed")}</span>`
          : html`<span class="bad">${this.t("gateFailed")}</span>`;
    return html`<div class="detail-head">
        <p>
          <strong>${this.t("version")} ${c.version}</strong>
          ${c.label ? html`<span class="muted">${c.label}</span>` : nothing}
        </p>
        ${
          c.runId && !c.isRunning
            ? html`<button type="button" class="button" @click=${() => this.openRun(c.runId)}>
              ${this.t("openRun")}
            </button>`
            : nothing
        }
      </div>
      <dl class="detail">
        <div>
          <dt>${this.t("passRate")}</dt>
          <dd class="num">
            ${c.isRunning ? this.t("running") : pct(c.passRate, locale)}
            ${
              c.ciLow !== null && c.ciHigh !== null
                ? html`<span class="muted" title=${this.t("interval")}>
                  (${pct(c.ciLow, locale)}–${pct(c.ciHigh, locale)})
                </span>`
                : nothing
            }
          </dd>
        </div>
        <div>
          <dt>${this.t("change")}</dt>
          <dd class="num ${c.regressed > 0 ? "bad" : c.delta !== null && c.delta > 0 ? "good" : ""}">
            ${pp(c.delta, locale)}
          </dd>
        </div>
        <div>
          <dt>${this.t("gate")}</dt>
          <dd>${gate}</dd>
        </div>
        <div>
          <dt>${this.t("cost")}</dt>
          <dd class="num">${usd(c.costMicroUsd, locale)}</dd>
        </div>
        <div>
          <dt>${this.t("latency")}</dt>
          <dd class="num">${duration(c.latencyP95Ms, locale)}</dd>
        </div>
        <div>
          <dt>${this.t("published")}</dt>
          <dd>${ago(c.publishedAt, locale)}</dd>
        </div>
        ${
          c.regressed > 0 || c.improved > 0
            ? html`<div>
              <dt>${this.t("casesChanged")}</dt>
              <dd>
                ${c.regressed > 0 ? html`<span class="bad">${this.t("worse", { count: c.regressed })}</span>` : nothing}
                ${c.improved > 0 ? html`<span class="good">${this.t("better", { count: c.improved })}</span>` : nothing}
              </dd>
            </div>`
            : nothing
        }
      </dl>`;
  }

  private openRun(runId: string | null): void {
    if (!runId) return;
    this.dispatchEvent(
      new CustomEvent("hyperion-open-run", { detail: { runId }, bubbles: true, composed: true }),
    );
  }
}
