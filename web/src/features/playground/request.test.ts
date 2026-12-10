import { expect, test } from "bun:test";
import { canRun, caseInputOf, caseKeyFrom, messagesToSend, varsOf } from "./request";

test("blank turns are not sent", () => {
  expect(
    messagesToSend([
      { role: "system", content: "  " },
      { role: "user", content: "Hai" },
    ]),
  ).toEqual([{ role: "user", content: "Hai" }]);
});

test("a request needs a user turn with text", () => {
  expect(canRun([{ role: "system", content: "Be brief." }])).toBe(false);
  expect(canRun([{ role: "user", content: " " }])).toBe(false);
  expect(canRun([{ role: "user", content: "Where is my order?" }])).toBe(true);
});

test("variables skip nameless rows and trim names", () => {
  expect(
    varsOf([
      { name: " order_id ", value: "INV-1" },
      { name: "", value: "ignored" },
    ]),
  ).toEqual({ order_id: "INV-1" });
});

test("case keys are kebab-case from the first user turn", () => {
  expect(caseKeyFrom([{ role: "user", content: "Paket saya belum sampai, INV-118204!" }])).toBe(
    "paket-saya-belum-sampai-inv-118204",
  );
  expect(caseKeyFrom([{ role: "user", content: "Café crème?" }])).toBe("cafe-creme");
  expect(caseKeyFrom([{ role: "user", content: "!!!" }])).toBe("playground-case");
  expect(caseKeyFrom([{ role: "user", content: "a".repeat(60) }]).length).toBe(48);
});

test("one user turn is stored as text, a conversation as messages", () => {
  expect(caseInputOf([{ role: "user", content: "Hai" }])).toBe("Hai");
  const convo = [
    { role: "system" as const, content: "Be brief." },
    { role: "user" as const, content: "Hai" },
  ];
  expect(caseInputOf(convo)).toEqual(convo);
});
