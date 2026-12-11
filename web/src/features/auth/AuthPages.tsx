import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Link, useNavigate, useSearch } from "@tanstack/react-router";
import { AlertTriangle, CircleAlert } from "lucide-react";
import { type FormEvent, useState } from "react";
import { ErrorCallout } from "../../components/Feedback";
import { Field } from "../../components/Field";
import { Logo } from "../../components/Logo";
import { ApiError, api } from "../../lib/api";
import { meKey } from "../../lib/session";
import type { Me, Org, Project, User } from "../../lib/types";
import { SsoSignIn, ssoErrorText } from "./SsoSignIn";

function AuthFrame({ title, children }: { title: string; children: React.ReactNode }) {
  return (
    <div className="auth">
      <div className="auth-col">
        <div className="auth-brand">
          <Logo size={28} />
          <span>Hyperion</span>
        </div>
        <h1>{title}</h1>
        {children}
      </div>
    </div>
  );
}

export function LoginPage() {
  const client = useQueryClient();
  const navigate = useNavigate();
  // `org` comes from a team's shared link; `ssoError` from a provider sign-in that did not finish.
  const search = useSearch({ strict: false }) as { org?: string; ssoError?: string };
  const [mode, setMode] = useState<"password" | "sso">(search.org ? "sso" : "password");
  const [email, setEmail] = useState("");
  const [password, setPassword] = useState("");
  const login = useMutation({
    mutationFn: () => api.post<{ user: User }>("/v1/auth/login", { email, password }),
    onSuccess: async () => {
      await client.invalidateQueries({ queryKey: meKey });
      navigate({ to: "/" });
    },
    onError: (error) => {
      if (error instanceof ApiError && error.is("sso_required")) setMode("sso");
    },
  });
  const submit = (e: FormEvent) => {
    e.preventDefault();
    login.mutate();
  };
  const isSsoRequired = login.error instanceof ApiError && login.error.is("sso_required");
  const notice = search.ssoError
    ? ssoErrorText(search.ssoError)
    : isSsoRequired
      ? ssoErrorText("sso_required")
      : null;
  return (
    <AuthFrame title="Sign in">
      {notice ? (
        <div className="callout" data-tone={isSsoRequired ? "warn" : "error"} role="alert">
          {isSsoRequired ? <AlertTriangle size={16} /> : <CircleAlert size={16} />}
          <div>
            <p>{notice}</p>
          </div>
        </div>
      ) : null}
      {mode === "sso" ? (
        <SsoSignIn initialOrg={search.org ?? ""} />
      ) : (
        <form className="form-grid" onSubmit={submit} noValidate>
          {login.error && !isSsoRequired ? <ErrorCallout error={login.error} /> : null}
          <Field label="Email">
            {(p) => (
              <input
                {...p}
                className="input"
                type="email"
                autoComplete="email"
                required
                value={email}
                onChange={(e) => setEmail(e.target.value)}
              />
            )}
          </Field>
          <Field label="Password">
            {(p) => (
              <input
                {...p}
                className="input"
                type="password"
                autoComplete="current-password"
                required
                value={password}
                onChange={(e) => setPassword(e.target.value)}
              />
            )}
          </Field>
          <button
            type="submit"
            className="btn btn-primary"
            data-loading={login.isPending}
            disabled={login.isPending}
          >
            Sign in
          </button>
        </form>
      )}
      <div className="auth-switch">
        <span className="auth-or">or</span>
        <button
          type="button"
          className="btn"
          onClick={() => setMode((m) => (m === "sso" ? "password" : "sso"))}
        >
          {mode === "sso" ? "Sign in with email and password" : "Sign in with single sign-on"}
        </button>
      </div>
      <p className="muted auth-alt">
        First time on this instance? <Link to="/signup">Create the first account</Link>
      </p>
    </AuthFrame>
  );
}

export function SignupPage() {
  const client = useQueryClient();
  const navigate = useNavigate();
  const [form, setForm] = useState({ name: "", email: "", password: "", orgName: "" });
  const signup = useMutation({
    mutationFn: () => api.post<{ user: User; org: Org }>("/v1/auth/signup", form),
    onSuccess: async () => {
      await client.invalidateQueries({ queryKey: meKey });
      navigate({ to: "/setup" });
    },
  });
  const fieldError = (name: string) =>
    signup.error instanceof ApiError ? signup.error.fieldError(name) : undefined;
  const set = (key: keyof typeof form) => (e: React.ChangeEvent<HTMLInputElement>) =>
    setForm((f) => ({ ...f, [key]: e.target.value }));
  return (
    <AuthFrame title="Create your account">
      <form
        className="form-grid"
        onSubmit={(e) => {
          e.preventDefault();
          signup.mutate();
        }}
        noValidate
      >
        {signup.error &&
        !(signup.error instanceof ApiError && signup.error.fieldErrors.length > 0) ? (
          <ErrorCallout error={signup.error} />
        ) : null}
        <Field label="Your name" error={fieldError("name")}>
          {(p) => (
            <input
              {...p}
              className="input"
              autoComplete="name"
              value={form.name}
              onChange={set("name")}
            />
          )}
        </Field>
        <Field label="Email" error={fieldError("email")}>
          {(p) => (
            <input
              {...p}
              className="input"
              type="email"
              autoComplete="email"
              value={form.email}
              onChange={set("email")}
            />
          )}
        </Field>
        <Field label="Password" hint="At least 12 characters." error={fieldError("password")}>
          {(p) => (
            <input
              {...p}
              className="input"
              type="password"
              autoComplete="new-password"
              value={form.password}
              onChange={set("password")}
            />
          )}
        </Field>
        <Field
          label="Organisation"
          hint="Your company or team. You can add more later."
          error={fieldError("orgName")}
        >
          {(p) => (
            <input
              {...p}
              className="input"
              autoComplete="organization"
              value={form.orgName}
              onChange={set("orgName")}
            />
          )}
        </Field>
        <button
          type="submit"
          className="btn btn-primary"
          data-loading={signup.isPending}
          disabled={signup.isPending}
        >
          Create account
        </button>
      </form>
      <p className="muted auth-alt">
        Already have an account? <Link to="/login">Sign in</Link>
      </p>
    </AuthFrame>
  );
}

/** First project for a new org, or a new org. Reached after sign-up or from the project switcher. */
export function SetupPage({ me }: { me: Me }) {
  const navigate = useNavigate();
  const client = useQueryClient();
  const firstOrg = me.orgs[0]?.org;
  const [orgId, setOrgId] = useState(firstOrg?.id ?? "__new");
  const [orgName, setOrgName] = useState("");
  const [projectName, setProjectName] = useState("");
  const create = useMutation({
    mutationFn: async () => {
      let targetOrg = orgId;
      if (orgId === "__new") {
        const org = await api.post<Org>("/v1/orgs", { name: orgName });
        targetOrg = org.id;
      }
      return api.post<Project>(`/v1/orgs/${targetOrg}/projects`, { name: projectName });
    },
    onSuccess: async (project) => {
      await client.invalidateQueries();
      navigate({ to: `/p/${project.id}` });
    },
  });
  return (
    <AuthFrame title="Create a project">
      <p className="muted">
        A project holds the agents you evaluate, their suites, runs and traces. Most teams start
        with one per product.
      </p>
      <form
        className="form-grid"
        onSubmit={(e) => {
          e.preventDefault();
          create.mutate();
        }}
      >
        {create.error ? <ErrorCallout error={create.error} /> : null}
        <Field label="Organisation">
          {(p) => (
            <select
              {...p}
              className="select"
              value={orgId}
              onChange={(e) => setOrgId(e.target.value)}
            >
              {me.orgs.map(({ org }) => (
                <option key={org.id} value={org.id}>
                  {org.name}
                </option>
              ))}
              <option value="__new">New organisation…</option>
            </select>
          )}
        </Field>
        {orgId === "__new" ? (
          <Field label="Organisation name">
            {(p) => (
              <input
                {...p}
                className="input"
                value={orgName}
                onChange={(e) => setOrgName(e.target.value)}
              />
            )}
          </Field>
        ) : null}
        <Field label="Project name" hint="For example: Customer support assistant.">
          {(p) => (
            <input
              {...p}
              className="input"
              value={projectName}
              onChange={(e) => setProjectName(e.target.value)}
            />
          )}
        </Field>
        <button
          type="submit"
          className="btn btn-primary"
          data-loading={create.isPending}
          disabled={
            create.isPending ||
            projectName.trim() === "" ||
            (orgId === "__new" && orgName.trim() === "")
          }
        >
          Create project
        </button>
      </form>
    </AuthFrame>
  );
}
