import { useQueries, useQuery } from "@tanstack/react-query";
import { ApiError, api } from "./api";
import type { Me, Project } from "./types";

export const meKey = ["me"] as const;

/** The signed-in person, or null when nobody is signed in. */
export function useMe() {
  return useQuery({
    queryKey: meKey,
    queryFn: async () => {
      try {
        return await api.get<Me>("/v1/me");
      } catch (error) {
        if (error instanceof ApiError && error.status === 401) return null;
        throw error;
      }
    },
    staleTime: 60_000,
  });
}

export function useProject(projectId: string) {
  return useQuery({
    queryKey: ["project", projectId],
    queryFn: () => api.get<Project>(`/v1/projects/${projectId}`),
    staleTime: 60_000,
  });
}

const orgProjectsQuery = (orgId: string | undefined) => ({
  queryKey: ["org-projects", orgId],
  queryFn: () => api.get<{ data: Project[] }>(`/v1/orgs/${orgId}/projects`, { limit: 200 }),
  enabled: Boolean(orgId),
  staleTime: 60_000,
});

export function useOrgProjects(orgId: string | undefined) {
  return useQuery(orgProjectsQuery(orgId));
}

/** Projects of several organisations, in the order given. */
export function useProjectsOfOrgs(orgIds: string[]) {
  return useQueries({ queries: orgIds.map(orgProjectsQuery) });
}

const LAST_PROJECT = "hyperion.lastProject";

export function rememberProject(projectId: string) {
  try {
    localStorage.setItem(LAST_PROJECT, projectId);
  } catch {
    // Storage can be unavailable (private mode); remembering is only a convenience.
  }
}

export function lastProject(): string | null {
  try {
    return localStorage.getItem(LAST_PROJECT);
  } catch {
    return null;
  }
}
