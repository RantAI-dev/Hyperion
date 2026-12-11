import { describe, expect, test } from "bun:test";
import { checksPassed, userFilter, viewOf, windowOf } from "./users";

describe("viewOf", () => {
  test("opens the tab the link names", () => {
    expect(viewOf({ view: "users" })).toBe("users");
    expect(viewOf({ view: "sessions" })).toBe("sessions");
  });

  test("falls back to the trace list for anything else", () => {
    for (const view of [undefined, "", "Users", "spans", 1]) {
      expect(viewOf({ view })).toBe("traces");
    }
  });
});

describe("userFilter", () => {
  test("reads the user id as sent, spaces and case kept", () => {
    expect(userFilter({ user: "Budi Santoso" })).toBe("Budi Santoso");
  });

  test("ignores an empty or non-text id", () => {
    for (const user of [undefined, "", 42, null]) expect(userFilter({ user })).toBeUndefined();
  });
});

describe("windowOf", () => {
  test("spans exactly the chosen days, both ends from one clock reading", () => {
    const now = Date.parse("2026-12-11T08:30:00.000Z");
    expect(windowOf(90, now)).toEqual({
      from: "2026-09-12T08:30:00.000Z",
      to: "2026-12-11T08:30:00.000Z",
    });
    const { from, to } = windowOf(7, now);
    expect(Date.parse(to) - Date.parse(from)).toBe(7 * 86_400_000);
  });
});

describe("checksPassed", () => {
  test("counts passed of scored", () => {
    expect(checksPassed({ count: 4, passed: 3 })).toBe("3 of 4");
  });

  test("is null when nothing was scored", () => {
    expect(checksPassed(null)).toBeNull();
    expect(checksPassed({ count: 0, passed: 0 })).toBeNull();
  });
});
