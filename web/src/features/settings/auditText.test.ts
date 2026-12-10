import { expect, test } from "bun:test";
import { actionText, actorText, subjectText } from "./auditText";

test("actions read as a resource and what happened to it", () => {
  expect(actionText("api_key.created")).toBe("API key created");
  expect(actionText("member.role_changed")).toBe("Member role changed");
  expect(actionText("target_version.published")).toBe("Agent version published");
  expect(actionText("playground.called")).toBe("Playground run");
});

test("an unknown action still reads", () => {
  expect(actionText("billing_plan.downgraded")).toBe("Billing plan downgraded");
  expect(actionText("heartbeat")).toBe("Heartbeat");
});

test("the subject comes from the first name-like field", () => {
  expect(subjectText({ data: { name: "Support bot", key: "support-bot" } })).toEqual({
    text: "Support bot",
    isCode: false,
  });
  expect(subjectText({ data: { key: "support-bot" } })).toEqual({
    text: "support-bot",
    isCode: true,
  });
  expect(subjectText({ data: { version: 7 } })).toEqual({ text: "v7", isCode: true });
  expect(subjectText({ data: { name: "  " } })).toBeNull();
  expect(subjectText({ data: {} })).toBeNull();
});

test("a user actor shows the member's name, other actors their kind", () => {
  const names = new Map([["u1", "Dewi Lestari"]]);
  expect(actorText({ actorType: "user", actorId: "u1" }, names)).toBe("Dewi Lestari");
  expect(actorText({ actorType: "user", actorId: "gone" }, names)).toBe("A former member");
  expect(actorText({ actorType: "api_key", actorId: "k1" }, names)).toBe("An API key");
});
