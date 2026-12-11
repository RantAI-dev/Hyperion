import { Http, type HttpOptions, HyperionError, sleep } from "./http";
import { Prompts } from "./prompts";
import type {
  ComparisonReport,
  EndUser,
  EndUserDetail,
  Feedback,
  GateResult,
  GuardDecision,
  Org,
  Page,
  Project,
  Run,
  Score,
  Suite,
  Target,
  TargetVersion,
  TraceDetail,
  UserListOptions,
  VersionQuality,
} from "./types";

export interface HyperionOptions
  extends Partial<Pick<HttpOptions, "fetch" | "maxRetries" | "timeoutMs">> {
  /** `hyp_sk_…`, from Settings → API keys. Defaults to `HYPERION_API_KEY`. */
  apiKey?: string;
  /** The Hyperion server, e.g. `https://hyperion.example.com`. Defaults to `HYPERION_URL`. */
  baseUrl?: string;
  /** Project id for project routes. Defaults to `HYPERION_PROJECT`. */
  project?: string;
  /** Current time in milliseconds; inject a fixed clock to test the prompt cache. */
  now?: () => number;
}

export interface PublishVersion {
  label?: string;
  model?: string;
  promptRevisions?: Record<string, string>;
  toolSet?: unknown;
  kbSnapshotHash?: string;
  changeKinds?: string[];
  configOverride?: unknown;
  metadata?: Record<string, unknown>;
}

export interface GateOutcome extends GateResult {
  runId: string;
  comparison: ComparisonReport | null;
}

const env = (name: string): string | undefined =>
  typeof process !== "undefined" ? process.env?.[name] : undefined;

/**
 * Client for the Hyperion REST API (docs/api.md). Writes that a host platform repeats on retry —
 * publishing a version, starting a run — take an idempotency key, generated when not given.
 */
export class Hyperion {
  private readonly http: Http;
  private readonly projectId: string | undefined;
  /** Fetches a prompt by label or version, with a cache and a fallback. */
  readonly prompts: Prompts;

  constructor(options: HyperionOptions = {}) {
    const baseUrl = options.baseUrl ?? env("HYPERION_URL");
    if (!baseUrl) throw new TypeError("Hyperion: baseUrl (or HYPERION_URL) is required.");
    const http: HttpOptions = {
      baseUrl,
      apiKey: options.apiKey ?? env("HYPERION_API_KEY") ?? "",
      userAgent: "hyperion-sdk-ts/0.1.0",
    };
    if (options.fetch) http.fetch = options.fetch;
    if (options.maxRetries !== undefined) http.maxRetries = options.maxRetries;
    if (options.timeoutMs !== undefined) http.timeoutMs = options.timeoutMs;
    this.http = new Http(http);
    this.projectId = options.project ?? env("HYPERION_PROJECT");
    this.prompts = new Prompts(
      this.http,
      (path) => this.project(path),
      options.now ?? (() => Date.now()),
      () => this.projectId ?? "",
    );
  }

  private project(path: string): string {
    if (!this.projectId) {
      throw new TypeError("Hyperion: project (or HYPERION_PROJECT) is required for this call.");
    }
    return `/v1/projects/${encodeURIComponent(this.projectId)}${path}`;
  }

  /** Walks every page of a list. */
  async *paginate<T>(path: string, query: Record<string, string | number | undefined> = {}) {
    let cursor: string | null = null;
    do {
      const page: Page<T> = await this.http.request<Page<T>>("GET", this.project(path), {
        query: { ...query, cursor: cursor ?? undefined },
      });
      yield* page.data;
      cursor = page.nextCursor;
    } while (cursor);
  }

  readonly targets = {
    get: (idOrKey: string) =>
      this.http.request<Target>("GET", this.project(`/targets/${seg(idOrKey)}`)),
    list: () => this.paginate<Target>("/targets"),
    /**
     * Records a new version of an agent and queues a run for every suite whose triggers match
     * (`publish` always matches). Call it from the host platform each time an agent is published.
     */
    publishVersion: (idOrKey: string, version: PublishVersion, idempotencyKey = randomKey()) =>
      this.http.request<{ version: TargetVersion; runs: Run[] }>(
        "POST",
        this.project(`/targets/${seg(idOrKey)}/versions`),
        { body: version, idempotencyKey },
      ),
    quality: (idOrKey: string, limit = 20) =>
      this.http
        .request<{ data: VersionQuality[] }>(
          "GET",
          this.project(`/targets/${seg(idOrKey)}/quality`),
          {
            query: { limit },
          },
        )
        .then((r) => r.data),
  };

  readonly runs = {
    get: (runId: string) => this.http.request<Run>("GET", this.project(`/runs/${seg(runId)}`)),
    /**
     * Queues a run. `trigger` records who asked for it: leave it out (or `"api"`) for a person or an
     * agent, and set `"ci"` from a pipeline so CI runs are told apart from manual ones in the history.
     */
    start: (
      body: {
        suiteId: string;
        targetId: string;
        targetVersionId?: string;
        trials?: number;
        budgetMicroUsd?: number;
        trigger?: "api" | "ci";
      },
      idempotencyKey = randomKey(),
    ) => this.http.request<Run>("POST", this.project("/runs"), { body, idempotencyKey }),
    cancel: (runId: string) =>
      this.http.request<Run>("POST", this.project(`/runs/${seg(runId)}/cancel`)),
    /** Polls until the run finishes, or throws `run_not_finished` after `timeoutMs`. */
    wait: async (
      runId: string,
      { timeoutMs = 600_000, intervalMs = 2_000, signal }: WaitOptions = {},
    ) => {
      const deadline = Date.now() + timeoutMs;
      for (;;) {
        const run = await this.http.request<Run>(
          "GET",
          this.project(`/runs/${seg(runId)}`),
          signal ? { signal } : {},
        );
        if (run.status !== "queued" && run.status !== "running") return run;
        if (Date.now() + intervalMs > deadline) {
          throw new HyperionError(
            409,
            "run_not_finished",
            "The run did not finish in time.",
            null,
            { runId },
          );
        }
        await sleep(intervalMs, signal);
      }
    },
  };

  /**
   * Evaluates the quality gate. With `waitSeconds`, the server waits for the run to finish first;
   * use it in CI right after `publishVersion`. The server accepts at most 25 seconds — enough to
   * answer before its request budget runs out — and answers `waitSeconds` above that with `400`.
   */
  gate(
    body:
      | { runId: string; waitSeconds?: number }
      | { suiteId: string; targetId: string; targetVersionId?: string; waitSeconds?: number },
  ) {
    return this.http.request<GateOutcome>("POST", this.project("/gate"), { body });
  }

  readonly suites = {
    list: () => this.paginate<Suite>("/suites"),
    /**
     * Pushes a suite file (YAML or JSON) as the source of truth for suite `key`. Safe to call on every
     * CI build: an unchanged file is a no-op.
     */
    pushSource: (
      key: string,
      source: string,
      where: { level?: "org" | "agent"; targetKey?: string; parentKey?: string } = {},
    ) =>
      this.http.request<{ suite: Suite; isChanged: boolean }>(
        "PUT",
        this.project(`/suites/by-key/${seg(key)}/source`),
        { text: source, contentType: "application/yaml", query: where },
      ),
  };

  readonly traces = {
    get: (traceId: string) =>
      this.http.request<TraceDetail>("GET", this.project(`/traces/${seg(traceId)}`)),
  };

  readonly users = {
    /** Every end user of the project, newest activity first unless `sort` says otherwise. */
    list: (options: UserListOptions = {}) =>
      this.paginate<EndUser>("/users", {
        from: options.from,
        to: options.to,
        q: options.q,
        sort: options.sort,
        limit: options.limit,
      }),
    /** One end user with their 20 newest sessions. */
    get: (externalUserId: string, options: { from?: string; to?: string } = {}) =>
      this.http.request<EndUserDetail>("GET", this.project(`/users/${seg(externalUserId)}`), {
        query: { from: options.from, to: options.to },
      }),
  };

  readonly feedback = {
    /** A user's thumbs up (1) or down (-1) on one traced answer. */
    create: (body: { traceId: string; value: 1 | -1; comment?: string; externalUserId?: string }) =>
      this.http.request<Feedback>("POST", this.project("/feedback"), { body }),
  };

  readonly scores = {
    /**
     * Posts scores production code produced for traces. One to 100 items; the whole batch is
     * stored or none of it. A trace that has not arrived yet still gets its scores.
     */
    create: (
      entries: {
        traceId: string;
        spanId?: string;
        metric: string;
        value: number;
        isPassed?: boolean;
        reason?: string;
      }[],
      idempotencyKey = randomKey(),
    ) =>
      this.http
        .request<{ data: Score[] }>("POST", this.project("/scores"), {
          body: { scores: entries },
          idempotencyKey,
        })
        .then((r) => r.data),
  };

  /**
   * Runs a guard policy inline. Call it on the host's hot path with the user's message (`input`
   * stage) or the agent's answer (`output` stage). The request is read-only; `text` in the reply is
   * the input with the policy's `redactKinds` applied.
   */
  guard(policyKey: string, text: string, options: { traceId?: string } = {}) {
    const body: { text: string; traceId?: string } = { text };
    if (options.traceId !== undefined) body.traceId = options.traceId;
    return this.http.request<GuardDecision>("POST", this.project(`/guard/${seg(policyKey)}`), {
      body,
    });
  }

  /** Host-platform provisioning with an org-level key: one Hyperion org and project per tenant. */
  readonly provisioning = {
    upsertOrg: (externalId: string, body: { name: string; slug?: string }) =>
      this.http.request<Org>("PUT", `/v1/provisioning/orgs/${seg(externalId)}`, { body }),
    upsertProject: (orgExternalId: string, projectExternalId: string, body: { name: string }) =>
      this.http.request<Project>(
        "PUT",
        `/v1/provisioning/orgs/${seg(orgExternalId)}/projects/${seg(projectExternalId)}`,
        { body },
      ),
  };
}

export interface WaitOptions {
  timeoutMs?: number;
  intervalMs?: number;
  signal?: AbortSignal;
}

const seg = (value: string) => encodeURIComponent(value);

function randomKey(): string {
  return globalThis.crypto.randomUUID();
}
