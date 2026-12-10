import { QueryClient } from "@tanstack/react-query";
import {
  createRootRouteWithContext,
  createRoute,
  createRouter,
  Navigate,
  Outlet,
} from "@tanstack/react-router";
import { ErrorCallout, SkeletonRows } from "../components/Feedback";
import { LoginPage, SetupPage, SignupPage } from "../features/auth";
import { lastProject, useMe, useOrgProjects } from "../lib/session";
import { projectRoutes } from "./project-routes";
import { Shell } from "./Shell";

export const queryClient = new QueryClient({
  defaultOptions: {
    queries: {
      retry: (failures, error) =>
        failures < 2 &&
        !(error instanceof Error && "status" in error && Number(error.status) < 500),
      refetchOnWindowFocus: false,
    },
  },
});

const root = createRootRouteWithContext<{ queryClient: QueryClient }>()({
  component: () => <Outlet />,
  notFoundComponent: () => (
    <div className="page">
      <ErrorCallout error={new Error("not found")} />
    </div>
  ),
});

function RequireUser({
  children,
}: {
  children: (me: NonNullable<ReturnType<typeof useMe>["data"]>) => React.ReactNode;
}) {
  const me = useMe();
  if (me.isPending) return <SkeletonRows rows={3} />;
  if (me.isError)
    return (
      <div className="page">
        <ErrorCallout error={me.error} retry={() => me.refetch()} />
      </div>
    );
  if (!me.data) return <Navigate to="/login" />;
  return <>{children(me.data)}</>;
}

function Home() {
  return <RequireUser>{(me) => <HomeRedirect orgId={me.orgs[0]?.org.id} />}</RequireUser>;
}

function HomeRedirect({ orgId }: { orgId: string | undefined }) {
  const projects = useOrgProjects(orgId);
  const remembered = lastProject();
  if (!orgId) return <Navigate to="/setup" />;
  if (projects.isPending) return <SkeletonRows rows={3} />;
  const list = projects.data?.data ?? [];
  const target = list.find((p) => p.id === remembered) ?? list[0];
  return target ? <Navigate to={`/p/${target.id}`} /> : <Navigate to="/setup" />;
}

const home = createRoute({ getParentRoute: () => root, path: "/", component: Home });
const login = createRoute({ getParentRoute: () => root, path: "/login", component: LoginPage });
const signup = createRoute({ getParentRoute: () => root, path: "/signup", component: SignupPage });
const setup = createRoute({
  getParentRoute: () => root,
  path: "/setup",
  component: () => <RequireUser>{(me) => <SetupPage me={me} />}</RequireUser>,
});

export const projectRoot = createRoute({
  getParentRoute: () => root,
  path: "/p/$projectId",
  component: () => <RequireUser>{() => <Shell />}</RequireUser>,
});

const tree = root.addChildren([
  home,
  login,
  signup,
  setup,
  projectRoot.addChildren(projectRoutes(projectRoot)),
]);

export const router = createRouter({
  routeTree: tree,
  context: { queryClient },
  defaultPreload: "intent",
  scrollRestoration: true,
  // Shown while a feature's chunk loads, and when a page throws while rendering.
  defaultPendingComponent: () => <SkeletonRows rows={6} />,
  defaultPendingMs: 150,
  defaultErrorComponent: ({ error, reset }) => <ErrorCallout error={error} retry={reset} />,
});
