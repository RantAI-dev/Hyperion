import { describe, expect, test } from "bun:test";
import type { PromptLabelEvent } from "../../lib/types";
import { describeMove } from "./labelMoves";

const move = (previousVersion: number | null, version: number | null): PromptLabelEvent => ({
  label: "production",
  version,
  previousVersion,
  actor: { kind: "user", id: "u1", name: "Rani" },
  createdAt: "2026-12-11T08:30:00.000Z",
});

describe("describeMove", () => {
  test("names what each kind of move did", () => {
    expect(describeMove(move(null, 1))).toBe("Set to v1");
    expect(describeMove(move(1, 2))).toBe("Moved from v1 to v2");
    expect(describeMove(move(2, 1))).toBe("Moved from v2 to v1");
    expect(describeMove(move(2, null))).toBe("Removed (was v2)");
  });
});
