import { css, html, nothing } from "lit";
import { HyperionElement, Loader } from "./base";
import { pct, pp } from "./format";
import type { MessageKey } from "./i18n";
import type { CaseChange, Run } from "./types";

const CHANGE_LABEL: Record<Exclude<CaseChange, "unchanged">, MessageKey> = {
  regressed: "gotWorse",
  improved: "gotBetter",
  added: "added",
  removed: "removed",
};

// Worse first: a reader opens this view to find out what broke.
const ORDER: CaseChange[] = ["regressed", "removed", "added", "improved"];

/** `<hyperion-run-diff run="…">`: which cases got worse or better than the previous version. */
export class HyperionRunDiff extends HyperionElement {
  static override properties = {
    ...HyperionElement.properties,
    run: {},
  };

  static override styles = [
    ...HyperionElement.styles,
    css`
      .summary {
        display: flex;
        flex-wrap: wrap;
        align-items: baseline;
        gap: 4px 16px;
        margin: 0 0 12px;
      }
      .case {
        font-family: var(--hyperion-font-data, ui-monospace, monospace);
        font-size: 0.93em;
        min-width: 10rem;
      }
      .mark {
        display: inline-block;
        width: 0.6em;
        height: 0.6em;
        margin-right: 6px;
        border-radius: 50%;
        background: currentColor;
      }
      .mark-worse {
        border-radius: 0;
        clip-path: polygon(50% 0, 100% 100%, 0 100%);
      }
      td.num,
      th.num {
        text-align: right;
      }
      td.change {
        white-space: nowrap;
      }
      .foot {
        margin: 12px 0 0;
      }
    `,
  ];

  declare run: string;

  private readonly data = new Loader<Run>(
    this,
    () => (this.run ? [this.run] : null),
    (client, signal) => client.get<Run>(`/runs/${encodeURIComponent(this.run)}`, signal),
  );

  constructor() {
    super();
    this.run = "";
  }

  override render() {
    return html`<section class="panel" aria-labelledby="title">
      ${this.renderLoad(this.data, (run) => this.renderRun(run))}
    </section>`;
  }

  private renderRun(run: Run) {
    const locale = this.uiLocale;
    const title = html`<h2 id="title">
      ${this.t("runTitle")}${
        run.targetVersion
          ? html` <span class="muted">${run.target.name} v${run.targetVersion.version}</span>`
          : nothing
      }
    </h2>`;
    if (run.status === "queued" || run.status === "running") {
      return html`${title}
        <p class="state" role="status">${this.t("runPending")}</p>`;
    }
    const report = run.comparison;
    if (!report) {
      return html`${title}
        <p class="state">${this.t("runEmpty")}</p>`;
    }
    const changed = report.cases
      .filter((c) => c.change !== "unchanged")
      .sort((a, b) => ORDER.indexOf(a.change) - ORDER.indexOf(b.change));
    return html`${title}
      <p class="summary">
        <span class="num">
          ${this.t("passRate")} <strong>${pct(run.summary?.passRate, locale)}</strong>
          <span class=${report.passRateDelta < 0 ? "bad" : report.passRateDelta > 0 ? "good" : "muted"}>
            ${pp(report.passRateDelta, locale)}
          </span>
        </span>
        ${
          report.regressed > 0
            ? html`<span class="bad">${this.t("worse", { count: report.regressed })}</span>`
            : nothing
        }
        ${
          report.improved > 0
            ? html`<span class="good">${this.t("better", { count: report.improved })}</span>`
            : nothing
        }
      </p>
      ${
        changed.length > 0
          ? html`<div class="scroll">
            <table>
              <thead>
                <tr>
                  <th scope="col">${this.t("caseKey")}</th>
                  <th scope="col">${this.t("change")}</th>
                  <th scope="col" class="num">${this.t("before")}</th>
                  <th scope="col" class="num">${this.t("after")}</th>
                </tr>
              </thead>
              <tbody>
                ${changed.map((c) => {
                  const change = c.change as Exclude<CaseChange, "unchanged">;
                  const tone = change === "regressed" || change === "removed" ? "bad" : "good";
                  return html`<tr>
                    <td class="case">${c.caseKey}</td>
                    <td class="change ${tone}">
                      <span
                        class="mark ${change === "regressed" ? "mark-worse" : ""}"
                        aria-hidden="true"
                      ></span
                      >${this.t(CHANGE_LABEL[change])}
                    </td>
                    <td class="num">${pct(c.basePassRate, locale)}</td>
                    <td class="num">${pct(c.headPassRate, locale)}</td>
                  </tr>`;
                })}
              </tbody>
            </table>
          </div>`
          : nothing
      }
      ${
        report.unchanged > 0
          ? html`<p class="foot muted">${this.t("unchangedCount", { count: report.unchanged })}</p>`
          : nothing
      }`;
  }
}
