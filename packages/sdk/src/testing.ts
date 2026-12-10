// Test helper: a fetch that records requests and answers from a queue.
export function fakeFetch(responses: (Response | Error)[]) {
  const calls: { url: string; method: string; headers: Headers; body: string | null }[] = [];
  const fetcher = (async (input: URL | string, init: RequestInit = {}) => {
    calls.push({
      url: String(input),
      method: init.method ?? "GET",
      headers: new Headers(init.headers),
      body: typeof init.body === "string" ? init.body : null,
    });
    const next = responses.shift();
    if (!next) throw new Error("unexpected request");
    if (next instanceof Error) throw next;
    return next;
  }) as unknown as typeof fetch;
  return { calls, fetcher };
}
