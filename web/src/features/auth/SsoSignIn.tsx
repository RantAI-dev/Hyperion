import { useMutation } from "@tanstack/react-query";
import { useState } from "react";
import { Field } from "../../components/Field";
import { api } from "../../lib/api";
import type { AuthMethods } from "../../lib/types";

/** What `/login?ssoError=<code>` means to the person who just came back from their provider. */
export function ssoErrorText(code: string): string {
  switch (code) {
    case "sso_account_conflict":
      return "Your identity provider signed you in, but that account can't join this organisation: its email belongs to someone who isn't a member, or the account was removed. Ask an owner to add you.";
    case "sso_required":
      return "Your organisation signs in through its identity provider. Continue with single sign-on below.";
    default:
      return "Single sign-on didn't finish, so you are not signed in. Start again; if it keeps failing, ask an admin to check the connection in Settings.";
  }
}

/** The start URL: the server redirects the browser to the org's provider and back. */
export function ssoStartUrl(orgSlug: string): string {
  return `/v1/auth/sso/${encodeURIComponent(orgSlug)}/start`;
}

/** Sign-in by organisation: ask which methods it offers, then hand the browser to its provider. */
export function SsoSignIn({ initialOrg }: { initialOrg: string }) {
  const [org, setOrg] = useState(initialOrg);
  const [problem, setProblem] = useState<string | null>(null);
  const start = useMutation({
    mutationFn: (slug: string) => api.get<AuthMethods>("/v1/auth/methods", { org: slug }),
    onSuccess: (methods, slug) => {
      if (methods.sso) {
        window.location.assign(ssoStartUrl(slug));
        return;
      }
      setProblem(
        "That organisation doesn't use single sign-on here. Check its short name, or sign in with your email and password.",
      );
    },
  });
  const slug = org.trim().toLowerCase();
  // While the browser is leaving for the provider the button stays busy, not clickable again.
  const isLeaving = start.isSuccess && start.data.sso;
  return (
    <form
      className="form-grid"
      onSubmit={(e) => {
        e.preventDefault();
        setProblem(null);
        start.mutate(slug);
      }}
      noValidate
    >
      <Field
        label="Organisation"
        hint="Its short name in Hyperion, such as acme. It is part of the sign-in link your admin shares."
        error={problem ?? (start.error ? "Couldn't reach the server. Try again." : undefined)}
      >
        {(p) => (
          <input
            {...p}
            className="input"
            autoComplete="organization"
            autoCapitalize="none"
            spellCheck={false}
            value={org}
            onChange={(e) => {
              setOrg(e.target.value);
              setProblem(null);
            }}
          />
        )}
      </Field>
      <button
        type="submit"
        className="btn btn-primary"
        data-loading={start.isPending || isLeaving}
        disabled={start.isPending || isLeaving || slug === ""}
      >
        Continue to your provider
      </button>
    </form>
  );
}
