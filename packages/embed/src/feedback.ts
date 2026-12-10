import { css, html, nothing } from "lit";
import { HyperionElement } from "./base";

type Phase = "ask" | "comment" | "sending" | "sent" | "failed";

/**
 * `<hyperion-feedback trace="…">`: thumbs up or down on one answer, with an optional comment on a
 * thumbs-down. The server takes the person from the token's `sub`, so a page cannot post feedback
 * as someone else. Fires `hyperion-feedback-sent` with `{ value }` once it is stored.
 */
export class HyperionFeedback extends HyperionElement {
  static override properties = {
    ...HyperionElement.properties,
    trace: {},
    phase: { state: true },
    value: { state: true },
  };

  static override styles = [
    ...HyperionElement.styles,
    css`
      :host {
        display: inline-block;
      }
      .ask {
        display: flex;
        flex-wrap: wrap;
        align-items: center;
        gap: 8px;
      }
      p {
        margin: 0;
      }
      .comment {
        display: grid;
        gap: 8px;
        margin-top: 8px;
        max-width: 28rem;
      }
      label {
        color: var(--_ink-2);
        font-size: 0.93em;
      }
      textarea {
        font: inherit;
        color: inherit;
        background: var(--_surface);
        border: 1px solid var(--_line);
        border-radius: calc(var(--_radius) - 2px);
        padding: 6px 8px;
        min-height: 4.5rem;
        resize: vertical;
      }
      .actions {
        display: flex;
        gap: 8px;
      }
      [aria-pressed="true"] {
        border-color: var(--_accent);
        color: var(--_accent);
      }
    `,
  ];

  declare trace: string;
  declare phase: Phase;
  declare value: 1 | -1 | null;
  private comment = "";

  constructor() {
    super();
    this.trace = "";
    this.phase = "ask";
    this.value = null;
  }

  override render() {
    const client = this.client;
    if (!client || !this.trace) return nothing;
    if (!client.can("feedback")) {
      return html`<p class="muted">${this.t("feedbackNotAllowed")}</p>`;
    }
    if (this.phase === "sent") {
      return html`<p role="status">${this.t("feedbackThanks")}</p>`;
    }
    const busy = this.phase === "sending";
    return html`<div class="ask" role="group" aria-labelledby="question">
        <p id="question">${this.t("feedbackQuestion")}</p>
        <button
          type="button"
          class="button"
          aria-pressed=${this.value === 1}
          ?disabled=${busy}
          @click=${() => this.send(1)}
        >
          ${this.t("feedbackYes")}
        </button>
        <button
          type="button"
          class="button"
          aria-pressed=${this.value === -1}
          ?disabled=${busy}
          @click=${() => {
            this.value = -1;
            this.phase = "comment";
          }}
        >
          ${this.t("feedbackNo")}
        </button>
      </div>
      ${
        this.phase === "comment" ||
        (busy && this.value === -1) ||
        (this.phase === "failed" && this.value === -1)
          ? html`<div class="comment">
            <label for="comment">${this.t("feedbackComment")}</label>
            <textarea
              id="comment"
              maxlength="2000"
              .value=${this.comment}
              ?disabled=${busy}
              @input=${(e: Event) => {
                this.comment = (e.target as HTMLTextAreaElement).value;
              }}
            ></textarea>
            <div class="actions">
              <button type="button" class="button" ?disabled=${busy} @click=${() => this.send(-1)}>
                ${this.t("feedbackSend")}
              </button>
            </div>
          </div>`
          : nothing
      }
      ${
        this.phase === "failed"
          ? html`<p role="alert" class="bad">${this.t("errorGeneric")}</p>`
          : nothing
      }`;
  }

  private async send(value: 1 | -1): Promise<void> {
    const client = this.client;
    if (!client) return;
    this.value = value;
    this.phase = "sending";
    const comment = value === -1 ? this.comment.trim() : "";
    try {
      await client.post("/feedback", {
        traceId: this.trace,
        value,
        ...(comment ? { comment } : {}),
      });
      this.phase = "sent";
      this.dispatchEvent(
        new CustomEvent("hyperion-feedback-sent", {
          detail: { value },
          bubbles: true,
          composed: true,
        }),
      );
    } catch (error) {
      this.reportError(error);
      this.phase = "failed";
    }
  }
}
