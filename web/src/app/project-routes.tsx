import { type AnyRoute, createRoute } from "@tanstack/react-router";
import { AgentPage, AgentsPage, NewAgentPage } from "../features/agents";
import { OverviewPage } from "../features/overview";
import { NewScanPage, RedteamPage, ScanPage } from "../features/redteam";
import { RunPage, RunsPage } from "../features/runs";
import { SettingsPage } from "../features/settings";
import { NewSuitePage, SuitePage, SuitesPage } from "../features/suites";
import { SessionPage, TracePage, TracesPage } from "../features/traces";

/** Every page inside a project. Each feature exports its pages from its index.ts. */
export function projectRoutes(parent: AnyRoute) {
  const route = (path: string, component: () => React.ReactNode) =>
    createRoute({ getParentRoute: () => parent, path, component });
  return [
    route("/", OverviewPage),
    route("/agents", AgentsPage),
    route("/agents/new", NewAgentPage),
    route("/agents/$targetId", AgentPage),
    route("/runs", RunsPage),
    route("/runs/$runId", RunPage),
    route("/suites", SuitesPage),
    route("/suites/new", NewSuitePage),
    route("/suites/$suiteId", SuitePage),
    route("/traces", TracesPage),
    route("/traces/$traceId", TracePage),
    route("/sessions/$sessionId", SessionPage),
    route("/redteam", RedteamPage),
    route("/redteam/new", NewScanPage),
    route("/redteam/$scanId", ScanPage),
    route("/settings", SettingsPage),
  ];
}
