import { type AnyRoute, createRoute, lazyRouteComponent } from "@tanstack/react-router";

// Each feature is its own chunk, loaded the first time one of its pages opens. Features export
// their pages from index.ts, so these imports are the only coupling between router and feature.
const agents = () => import("../features/agents");
const connect = () => import("../features/connect");
const guard = () => import("../features/guard");
const library = () => import("../features/library");
const monitors = () => import("../features/monitors");
const playground = () => import("../features/playground");
const overview = () => import("../features/overview");
const redteam = () => import("../features/redteam");
const review = () => import("../features/review");
const runs = () => import("../features/runs");
const settings = () => import("../features/settings");
const suites = () => import("../features/suites");
const traces = () => import("../features/traces");

/** Every page inside a project. */
export function projectRoutes(parent: AnyRoute) {
  const route = <M extends Record<string, unknown>>(
    path: string,
    load: () => Promise<M>,
    page: keyof M & string,
  ) =>
    createRoute({
      getParentRoute: () => parent,
      path,
      component: lazyRouteComponent(
        load as () => Promise<Record<string, () => React.ReactNode>>,
        page,
      ),
    });
  return [
    route("/", overview, "OverviewPage"),
    route("/agents", agents, "AgentsPage"),
    route("/agents/new", agents, "NewAgentPage"),
    route("/agents/$targetId", agents, "AgentPage"),
    route("/runs", runs, "RunsPage"),
    route("/runs/$runId", runs, "RunPage"),
    route("/playground", playground, "PlaygroundPage"),
    route("/suites", suites, "SuitesPage"),
    route("/suites/new", suites, "NewSuitePage"),
    route("/suites/import", suites, "ImportSuitePage"),
    route("/suites/$suiteId", suites, "SuitePage"),
    route("/traces", traces, "TracesPage"),
    route("/traces/connect", connect, "ConnectPage"),
    route("/traces/$traceId", traces, "TracePage"),
    route("/sessions/$sessionId", traces, "SessionPage"),
    route("/users/$externalUserId", traces, "UserPage"),
    route("/guard", guard, "GuardPage"),
    route("/redteam", redteam, "RedteamPage"),
    route("/redteam/new", redteam, "NewScanPage"),
    route("/redteam/$scanId", redteam, "ScanPage"),
    route("/settings", settings, "SettingsPage"),
    route("/monitors", monitors, "MonitorsPage"),
    route("/review", review, "ReviewPage"),
    route("/datasets", library, "DatasetsPage"),
    route("/datasets/$datasetId", library, "DatasetPage"),
    route("/prompts", library, "PromptsPage"),
    route("/prompts/$promptKey", library, "PromptPage"),
    route("/judges", library, "JudgesPage"),
  ];
}
