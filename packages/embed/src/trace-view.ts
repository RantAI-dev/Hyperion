import { css, html, nothing } from "lit";
import { HyperionElement, Loader } from "./base";
import { duration } from "./format";
import { spanRows } from "./trace-tree";
import type { Trace } from "./types";

/** `<hyperion-trace trace="…">`: the steps of one conversation turn, with timing and text. */
export class HyperionTrace extends HyperionElement {
  static override properties = {
    ...HyperionElement.properties,
    trace: {},
    open: { state: true },
  };

  static override styles = [
    ...HyperionElement.styles,
    css`
      ol {
        list-style: none;
        margin: 0;
        padding: 0;
        border: 1px solid var(--_line);
        border-radius: calc(var(--_radius) - 2px);
      }
      li + li {
        border-top: 1px solid var(--_line);
      }
      .row {
        display: grid;
        grid-template-columns: minmax(8rem, 2fr) 3fr auto;
        align-items: center;
        gap: 12px;
        width: 100%;
        border: 0;
        background: transparent;
        text-align: left;
        padding: 8px 10px;
        min-height: 40px;
      }
      .row:hover,
      .row[aria-expanded="true"] {
        background: var(--_sunken);
      }
      .name {
        overflow: hidden;
        text-overflow: ellipsis;
        white-space: nowrap;
      }
      .track {
        position: relative;
        height: 8px;
        border-radius: 4px;
        background: var(--_sunken);
      }
      .bar {
        position: absolute;
        top: 0;
        bottom: 0;
        border-radius: 4px;
        background: var(--_accent);
      }
      .row[data-status="error"] .bar {
        background: var(--_bad);
      }
      .row[data-status="error"] .name {
        color: var(--_bad);
      }
      .text {
        padding: 4px 10px 12px;
        display: grid;
        gap: 8px;
      }
      .text h3 {
        margin: 0;
        font-size: 0.86em;
        font-weight: 600;
        color: var(--_ink-2);
      }
      pre {
        margin: 2px 0 0;
        padding: 8px 10px;
        background: var(--_sunken);
        border-radius: calc(var(--_radius) - 4px);
        white-space: pre-wrap;
        overflow-wrap: anywhere;
        max-height: 16rem;
        overflow: auto;
        font-family: var(--hyperion-font-data, ui-monospace, monospace);
        font-size: 0.9em;
      }
      @container (max-width: 30rem) {
        .row {
          grid-template-columns: 1fr auto;
        }
        .track {
          grid-column: 1 / -1;
          grid-row: 2;
        }
      }
    `,
  ];

  declare trace: string;
  declare open: string | null;

  private readonly data = new Loader<Trace>(
    this,
    () => (this.trace ? [this.trace] : null),
    (client, signal) => client.get<Trace>(`/traces/${encodeURIComponent(this.trace)}`, signal),
  );

  constructor() {
    super();
    this.trace = "";
    this.open = null;
  }

  override render() {
    return html`<section class="panel" aria-labelledby="title">
      ${this.renderLoad(this.data, (trace) => this.renderTrace(trace))}
    </section>`;
  }

  private renderTrace(trace: Trace) {
    const locale = this.uiLocale;
    const rows = spanRows(trace.spans);
    const head = html`<h2 id="title">
      ${this.t("traceTitle")} <span class="muted num">${duration(trace.durationMs, locale)}</span>
    </h2>`;
    if (rows.length === 0) {
      return html`${head}
        <p class="state">${this.t("traceEmpty")}</p>`;
    }
    return html`${head}
      <ol>
        ${rows.map(({ span, depth, offset, width }) => {
          const isOpen = this.open === span.spanId;
          const hasText = Boolean(span.input || span.output);
          return html`<li>
            <button
              type="button"
              class="row"
              data-status=${span.status}
              aria-expanded=${hasText ? String(isOpen) : nothing}
              ?disabled=${!hasText}
              @click=${() => {
                this.open = isOpen ? null : span.spanId;
              }}
            >
              <span class="name" style="padding-left: ${depth * 14}px" title=${span.name}>
                ${span.name}${
                  span.status === "error"
                    ? html` <span class="bad">(${this.t("stepError")})</span>`
                    : nothing
                }
              </span>
              <span class="track" aria-hidden="true">
                <span class="bar" style="left: ${offset * 100}%; width: ${width * 100}%"></span>
              </span>
              <span class="num muted">${duration(span.durationMs, locale)}</span>
            </button>
            ${
              isOpen
                ? html`<div class="text">
                  ${
                    span.input
                      ? html`<div><h3>${this.t("input")}</h3><pre>${span.input}</pre></div>`
                      : nothing
                  }
                  ${
                    span.output
                      ? html`<div><h3>${this.t("output")}</h3><pre>${span.output}</pre></div>`
                      : nothing
                  }
                </div>`
                : nothing
            }
          </li>`;
        })}
      </ol>`;
  }
}
