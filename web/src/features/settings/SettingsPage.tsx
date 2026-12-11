import { useNavigate, useSearch } from "@tanstack/react-router";
import { useTopbar } from "../../app/Shell";
import { ErrorCallout, SkeletonRows } from "../../components/Feedback";
import { PageHead } from "../../components/Page";
import { Tabs } from "../../components/Tabs";
import { useProjectId } from "../../lib/hooks";
import { useMe, useProject } from "../../lib/session";
import { ApiKeys } from "./ApiKeys";
import { AuditLog } from "./AuditLog";
import { Embedding } from "./Embedding";
import { Members } from "./Members";
import { ModelPrices } from "./ModelPrices";
import { ProjectForm } from "./ProjectForm";
import { Provisioning } from "./Provisioning";
import { Secrets } from "./Secrets";
import { SingleSignOn } from "./SingleSignOn";
import { TraceExports } from "./TraceExports";

type Tab =
  | "project"
  | "keys"
  | "secrets"
  | "members"
  | "sso"
  | "embed"
  | "export"
  | "audit"
  | "prices";

const TABS: [Tab, string][] = [
  ["project", "Project"],
  ["keys", "API keys"],
  ["secrets", "Secrets"],
  ["members", "Members"],
  ["sso", "Sign-in and provisioning"],
  ["embed", "Embedding"],
  ["export", "Trace export"],
  ["audit", "Audit log"],
  ["prices", "Model prices"],
];

export function SettingsPage() {
  const projectId = useProjectId();
  // The tab lives in the URL so a link (or the back button) lands on the same tab.
  const search = useSearch({ strict: false }) as { tab?: string };
  const navigate = useNavigate();
  const setTab = (next: Tab) =>
    navigate({ to: ".", search: next === "project" ? {} : { tab: next }, replace: true });
  const me = useMe();
  const project = useProject(projectId);
  useTopbar([{ label: "Settings" }]);
  if (project.isPending || me.isPending) return <SkeletonRows rows={8} />;
  if (project.isError)
    return <ErrorCallout error={project.error} retry={() => project.refetch()} />;
  if (me.isError || !me.data) return <ErrorCallout error={me.error} retry={() => me.refetch()} />;
  const p = project.data;
  const role = me.data.orgs.find((o) => o.org.id === p.orgId)?.role;
  const isAdmin = role === "owner" || role === "admin";
  const isInstanceAdmin = me.data.user.isInstanceAdmin;
  // Single sign-on and the audit log are for owners and admins, and the price list for whoever
  // runs this instance; anyone else lands on the project tab.
  const tabs = TABS.filter(
    ([id]) => ((id !== "audit" && id !== "sso") || isAdmin) && (id !== "prices" || isInstanceAdmin),
  );
  const tab: Tab = tabs.find(([id]) => id === search.tab)?.[0] ?? "project";
  return (
    <>
      <PageHead
        title="Settings"
        description={`${p.name}, in ${me.data.orgs.find((o) => o.org.id === p.orgId)?.org.name ?? "your organisation"}.`}
      />
      <Tabs label="Settings" tabs={tabs} value={tab} onChange={setTab} />
      {!isAdmin && tab !== "members" && tab !== "audit" && tab !== "prices" && tab !== "sso" ? (
        <p className="muted">
          Only owners and admins can change these settings. You can still read them.
        </p>
      ) : null}
      {tab === "project" ? <ProjectForm project={p} /> : null}
      {tab === "keys" ? <ApiKeys projectId={p.id} /> : null}
      {tab === "secrets" ? <Secrets projectId={p.id} /> : null}
      {tab === "members" ? (
        <Members orgId={p.orgId} myUserId={me.data.user.id} canManage={isAdmin} />
      ) : null}
      {tab === "sso" ? (
        <>
          <SingleSignOn
            orgId={p.orgId}
            orgName={
              me.data.orgs.find((o) => o.org.id === p.orgId)?.org.name ?? "your organisation"
            }
          />
          <Provisioning orgId={p.orgId} />
        </>
      ) : null}
      {tab === "embed" ? <Embedding orgId={p.orgId} projectId={p.id} /> : null}
      {tab === "export" ? <TraceExports projectId={p.id} canManage={isAdmin} /> : null}
      {tab === "audit" ? <AuditLog orgId={p.orgId} projectId={p.id} /> : null}
      {tab === "prices" ? <ModelPrices /> : null}
    </>
  );
}
