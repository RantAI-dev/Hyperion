import { useInfiniteQuery } from "@tanstack/react-query";
import { useParams } from "@tanstack/react-router";
import { useEffect, useState } from "react";
import { api } from "./api";
import type { Page } from "./types";

export function useProjectId(): string {
  const { projectId } = useParams({ strict: false }) as { projectId?: string };
  return projectId ?? "";
}

/**
 * A cursor-paged list: `rows` is every loaded row; `fetchNextPage` loads the next page.
 * `refetchInterval` may depend on the loaded rows, for lists that poll while something is running.
 */
export function usePaged<T>(
  key: unknown[],
  path: string,
  query: Record<string, string | number | boolean | undefined> = {},
  options: { refetchInterval?: number | false | ((rows: T[]) => number | false) } = {},
) {
  const { refetchInterval } = options;
  const q = useInfiniteQuery({
    queryKey: [...key, query],
    queryFn: ({ pageParam }) =>
      api.get<Page<T>>(path, { ...query, limit: 50, cursor: pageParam ?? undefined }),
    initialPageParam: null as string | null,
    getNextPageParam: (last) => last.nextCursor,
    refetchInterval:
      typeof refetchInterval === "function"
        ? (query) => refetchInterval(query.state.data?.pages.flatMap((p) => p.data) ?? [])
        : (refetchInterval ?? false),
  });
  return {
    ...q,
    rows: q.data?.pages.flatMap((p) => p.data) ?? [],
  };
}

/** `value`, once it has stopped changing for `delayMs`: a request per pause, not per keystroke. */
export function useDebounced<T>(value: T, delayMs = 400): T {
  const [settled, setSettled] = useState(value);
  useEffect(() => {
    const timer = window.setTimeout(() => setSettled(value), delayMs);
    return () => window.clearTimeout(timer);
  }, [value, delayMs]);
  return settled;
}
