import { html, LitElement, type ReactiveController, type TemplateResult } from "lit";
import { EmbedApiError, HyperionClient, type TokenProvider } from "./client";
import { type MessageKey, resolveLocale, t } from "./i18n";
import { theme } from "./theme";

// The script is served by the Hyperion server, so its own origin is the API's unless told otherwise.
const SCRIPT_ORIGIN = (() => {
  try {
    return new URL(import.meta.url).origin;
  } catch {
    return "";
  }
})();

type LoadState<T> =
  | { status: "idle" }
  | { status: "loading" }
  | { status: "ready"; data: T }
  | { status: "error"; error: unknown };

/**
 * Loads one resource for an element and reloads it when its inputs change. A newer load aborts the
 * older one, so a fast attribute change never shows stale data.
 */
export class Loader<T> implements ReactiveController {
  state: LoadState<T> = { status: "idle" };
  private key = "";
  private abort: AbortController | null = null;

  constructor(
    private readonly host: HyperionElement,
    private readonly inputs: () => unknown[] | null,
    private readonly load: (client: HyperionClient, signal: AbortSignal) => Promise<T>,
  ) {
    host.addController(this);
  }

  hostUpdate(): void {
    const inputs = this.inputs();
    const client = this.host.client;
    const key = inputs && client ? JSON.stringify([client.project, ...inputs]) : "";
    if (key === this.key) return;
    this.key = key;
    if (key) this.run();
  }

  hostDisconnected(): void {
    this.abort?.abort();
    this.key = "";
  }

  reload(): void {
    if (this.key) this.run();
  }

  private run(): void {
    const client = this.host.client;
    if (!client) return;
    this.abort?.abort();
    const abort = new AbortController();
    this.abort = abort;
    this.state = { status: "loading" };
    this.load(client, abort.signal).then(
      (data) => {
        if (abort.signal.aborted) return;
        this.state = { status: "ready", data };
        this.host.requestUpdate();
      },
      (error: unknown) => {
        if (abort.signal.aborted) return;
        this.state = { status: "error", error };
        this.host.reportError(error);
        this.host.requestUpdate();
      },
    );
  }
}

/** Shared attributes, the API client and loading and error states for every `<hyperion-*>` element. */
export class HyperionElement extends LitElement {
  static override properties = {
    baseUrl: { attribute: "base-url" },
    token: {},
    locale: {},
    tokenProvider: { attribute: false },
  };

  static override styles = [theme];

  declare baseUrl: string;
  declare token: string;
  declare locale: string;
  /** Called for a new token when the current one is about to expire or is refused. */
  declare tokenProvider: TokenProvider | null;

  private cachedClient: HyperionClient | null = null;
  private clientKey: unknown[] = [];

  constructor() {
    super();
    this.baseUrl = "";
    this.token = "";
    this.locale = "";
    this.tokenProvider = null;
  }

  get client(): HyperionClient | null {
    if (!this.token) return null;
    const key = [this.baseUrl, this.token, this.tokenProvider];
    if (!this.cachedClient || key.some((k, i) => k !== this.clientKey[i])) {
      this.clientKey = key;
      this.cachedClient = new HyperionClient({
        baseUrl: this.baseUrl || SCRIPT_ORIGIN,
        token: this.token,
        tokenProvider: this.tokenProvider,
        // Keep the refreshed token without rebuilding the client or reloading the view.
        onToken: (next) => {
          this.clientKey[1] = next;
          this.token = next;
        },
      });
    }
    return this.cachedClient;
  }

  get uiLocale(): "en" | "id" {
    return resolveLocale(
      this.locale || this.closest("[lang]")?.getAttribute("lang") || navigator.language,
    );
  }

  t(key: MessageKey, vars?: Record<string, string | number>): string {
    return t(this.uiLocale, key, vars);
  }

  /** Tells the host when it has to act: the token expired and no provider was given. */
  reportError(error: unknown): void {
    if (error instanceof EmbedApiError && error.status === 401 && !this.tokenProvider) {
      this.dispatchEvent(
        new CustomEvent("hyperion-token-expired", { bubbles: true, composed: true }),
      );
    }
  }

  protected renderLoad<T>(loader: Loader<T>, ready: (data: T) => TemplateResult): TemplateResult {
    const state = loader.state;
    if (state.status === "ready") return ready(state.data);
    if (state.status === "error") {
      return html`<div class="state" role="alert">
        <p>${this.t(errorKey(state.error))}</p>
        <button class="button" type="button" @click=${() => loader.reload()}>
          ${this.t("retry")}
        </button>
      </div>`;
    }
    return html`<div class="state" role="status" aria-live="polite">${this.t("loading")}</div>`;
  }
}

function errorKey(error: unknown): MessageKey {
  if (!(error instanceof EmbedApiError)) return "errorGeneric";
  if (error.status === 401) return "errorUnauthenticated";
  if (error.status === 403) return "errorForbidden";
  if (error.status === 404) return "errorNotFound";
  return "errorGeneric";
}
