import { describe, expect, test } from "bun:test";
import type { Trace } from "../../lib/types";
import { firstArrival } from "./firstTrace";

const trace = (id: string) => ({ id }) as Trace;

describe("firstArrival", () => {
  test("waits until the first load has set the baseline", () => {
    expect(firstArrival(undefined, trace("a"))).toBeNull();
  });

  test("the newest trace at first load is not an arrival", () => {
    expect(firstArrival("a", trace("a"))).toBeNull();
  });

  test("a different newest trace is, including the first in an empty project", () => {
    expect(firstArrival("a", trace("b"))?.id).toBe("b");
    expect(firstArrival(null, trace("b"))?.id).toBe("b");
  });

  test("an empty project stays waiting", () => {
    expect(firstArrival(null, undefined)).toBeNull();
  });
});
