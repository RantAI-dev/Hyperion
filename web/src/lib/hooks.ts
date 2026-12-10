import { useInfiniteQuery } from "@tanstack/react-query";
import { useParams } from "@tanstack/react-router";
import { api } from "./api";
import type { Page } from "./types";

export function useProjectId(): string {
  const { projectId } = useParams({ strict: false }) as { projectId?: string };
  return projectId ?? "";
}

/** A cursor-paged list: `data` is every loaded row; `loadMore` fetches the next page. */
export function usePaged<T>(
  key: unknown[],
  path: string,
  query: Record<string, string | number | boolean | undefined> = {},
) {
  const q = useInfiniteQuery({
    queryKey: [...key, query],
    queryFn: ({ pageParam }) =>
      api.get<Page<T>>(path, { ...query, limit: 50, cursor: pageParam ?? undefined }),
    initialPageParam: null as string | null,
    getNextPageParam: (last) => last.nextCursor,
  });
  return {
    ...q,
    rows: q.data?.pages.flatMap((p) => p.data) ?? [],
  };
}
