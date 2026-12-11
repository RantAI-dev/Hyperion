import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Link, Outlet, useNavigate, useParams } from "@tanstack/react-router";
import {
  Activity,
  Bot,
  ChevronRight,
  ClipboardCheck,
  Database,
  FileText,
  FlaskConical,
  Gauge,
  LayoutGrid,
  ListChecks,
  LogOut,
  Menu,
  MessageSquareText,
  Moon,
  Scale,
  Settings,
  ShieldAlert,
  ShieldCheck,
  Sun,
} from "lucide-react";
import { createContext, type ReactNode, useContext, useEffect, useMemo, useState } from "react";
import { Logo } from "../components/Logo";
import { api } from "../lib/api";
import { meKey, rememberProject, useMe, useProjectsOfOrgs } from "../lib/session";

export interface Crumb {
  label: string;
  to?: string;
  /** Query parameters for `to`, such as the tab a list page opens on. */
  search?: Record<string, string>;
}

const CrumbContext = createContext<(crumbs: Crumb[], actions?: ReactNode) => void>(() => {});

/** Pages declare their breadcrumb trail and top-bar actions; the shell renders them. */
export function useTopbar(crumbs: Crumb[], actions?: ReactNode) {
  const set = useContext(CrumbContext);
  const key = crumbs
    .map((c) => `${c.label}|${c.to ?? ""}|${new URLSearchParams(c.search).toString()}`)
    .join("/");
  // biome-ignore lint/correctness/useExhaustiveDependencies: the key captures the crumbs' content
  useEffect(() => set(crumbs, actions), [key, actions, set]);
}

const NAV: { title: string; items: { to: string; label: string; icon: typeof Bot }[] }[] = [
  {
    title: "Quality",
    items: [
      { to: "", label: "Overview", icon: LayoutGrid },
      { to: "/agents", label: "Agents", icon: Bot },
      { to: "/suites", label: "Suites", icon: ListChecks },
      { to: "/runs", label: "Runs", icon: FlaskConical },
      { to: "/playground", label: "Playground", icon: MessageSquareText },
    ],
  },
  {
    title: "Production",
    items: [
      { to: "/traces", label: "Traces", icon: Activity },
      { to: "/review", label: "Review", icon: ClipboardCheck },
      { to: "/monitors", label: "Monitors", icon: Gauge },
    ],
  },
  {
    title: "Safety",
    items: [
      { to: "/guard", label: "Guard", icon: ShieldCheck },
      { to: "/redteam", label: "Red team", icon: ShieldAlert },
    ],
  },
  {
    title: "Library",
    items: [
      { to: "/datasets", label: "Datasets", icon: Database },
      { to: "/prompts", label: "Prompts", icon: FileText },
      { to: "/judges", label: "Judges", icon: Scale },
    ],
  },
];

export function Shell() {
  const { projectId } = useParams({ strict: false }) as { projectId?: string };
  const me = useMe();
  const [crumbs, setCrumbs] = useState<Crumb[]>([]);
  const [actions, setActions] = useState<ReactNode>(null);
  const [isOpen, setOpen] = useState(false);
  const setTopbar = useMemo(
    () => (next: Crumb[], nextActions?: ReactNode) => {
      setCrumbs(next);
      setActions(nextActions ?? null);
    },
    [],
  );

  useEffect(() => {
    if (projectId) rememberProject(projectId);
  }, [projectId]);

  const base = `/p/${projectId}`;
  return (
    <CrumbContext.Provider value={setTopbar}>
      <div className="shell">
        <nav className="rail" aria-label="Main" data-open={isOpen}>
          <Link to={base} className="rail-brand">
            <Logo />
            Hyperion
          </Link>
          <button
            type="button"
            className="icon-btn rail-toggle"
            aria-label={isOpen ? "Close menu" : "Open menu"}
            aria-expanded={isOpen}
            onClick={() => setOpen((v) => !v)}
          >
            <Menu size={18} />
          </button>
          <ProjectSwitcher projectId={projectId} orgs={me.data?.orgs ?? []} />
          {NAV.map((group) => (
            <div className="rail-group" key={group.title}>
              <div className="rail-group-title">{group.title}</div>
              {group.items.map((item) => (
                <Link
                  key={item.label}
                  to={`${base}${item.to}`}
                  className="rail-link"
                  activeOptions={{ exact: item.to === "" }}
                  onClick={() => setOpen(false)}
                >
                  <item.icon size={16} strokeWidth={1.75} />
                  {item.label}
                </Link>
              ))}
            </div>
          ))}
          <div className="rail-group">
            <Link to={`${base}/settings`} className="rail-link" onClick={() => setOpen(false)}>
              <Settings size={16} strokeWidth={1.75} />
              Settings
            </Link>
          </div>
          <RailFoot name={me.data?.user.name || me.data?.user.email || ""} />
        </nav>
        <div className="main">
          <header className="topbar">
            <nav className="crumbs" aria-label="Breadcrumb">
              {crumbs.map((c, i) => (
                <span
                  key={`${c.to ?? ""}?${new URLSearchParams(c.search)}#${c.label}`}
                  style={{ display: "contents" }}
                >
                  {i > 0 ? <ChevronRight size={14} aria-hidden="true" /> : null}
                  {c.to && i < crumbs.length - 1 ? (
                    <Link to={c.to} search={c.search}>
                      {c.label}
                    </Link>
                  ) : (
                    <span aria-current={i === crumbs.length - 1 ? "page" : undefined}>
                      {c.label}
                    </span>
                  )}
                </span>
              ))}
            </nav>
            <div className="topbar-actions">{actions}</div>
          </header>
          <main className="page" id="content">
            <Outlet />
          </main>
        </div>
      </div>
    </CrumbContext.Provider>
  );
}

function ProjectSwitcher({
  projectId,
  orgs,
}: {
  projectId: string | undefined;
  orgs: { org: { id: string; name: string } }[];
}) {
  const navigate = useNavigate();
  // The queries live here, not in per-org children, so the select re-renders when options arrive
  // and React re-applies its value; otherwise the browser falls back to the last option.
  const projects = useProjectsOfOrgs(orgs.map(({ org }) => org.id));
  const isKnown = projects.some((q) => q.data?.data.some((p) => p.id === projectId));
  return (
    <div className="rail-scope">
      <label className="visually-hidden" htmlFor="project-switcher">
        Project
      </label>
      <select
        id="project-switcher"
        value={projectId ?? ""}
        onChange={(e) => {
          if (e.target.value === "__new") navigate({ to: "/setup" });
          else navigate({ to: `/p/${e.target.value}` });
        }}
      >
        {projectId && !isKnown ? (
          <option value={projectId} disabled>
            Loading projects…
          </option>
        ) : null}
        {orgs.map(({ org }, i) => (
          <optgroup key={org.id} label={org.name}>
            {(projects[i]?.data?.data ?? []).map((p) => (
              <option key={p.id} value={p.id}>
                {p.name}
              </option>
            ))}
          </optgroup>
        ))}
        <option value="__new">New organisation or project…</option>
      </select>
    </div>
  );
}

function RailFoot({ name }: { name: string }) {
  const client = useQueryClient();
  const navigate = useNavigate();
  const logout = useMutation({
    mutationFn: () => api.post("/v1/auth/logout"),
    onSettled: () => {
      client.setQueryData(meKey, null);
      client.clear();
      navigate({ to: "/login" });
    },
  });
  const [theme, setTheme] = useState(() => document.documentElement.dataset.theme ?? "");
  const isDark =
    theme === "dark" || (theme === "" && window.matchMedia("(prefers-color-scheme: dark)").matches);
  const toggle = () => {
    const next = isDark ? "light" : "dark";
    document.documentElement.dataset.theme = next;
    try {
      localStorage.setItem("hyperion.theme", next);
    } catch {
      // Theme preference is a convenience; without storage it lasts for this page only.
    }
    setTheme(next);
  };
  return (
    <div className="rail-foot">
      <span style={{ overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
        {name}
      </span>
      <span style={{ display: "flex", gap: 2 }}>
        <button
          type="button"
          className="icon-btn"
          onClick={toggle}
          aria-label={isDark ? "Use light theme" : "Use dark theme"}
        >
          {isDark ? <Sun size={16} /> : <Moon size={16} />}
        </button>
        <button
          type="button"
          className="icon-btn"
          onClick={() => logout.mutate()}
          aria-label="Sign out"
        >
          <LogOut size={16} />
        </button>
      </span>
    </div>
  );
}
