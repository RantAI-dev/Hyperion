import { describe, expect, test } from "bun:test";
import { ApiError } from "../../lib/api";
import { importLineErrors } from "./importErrors";

const rejected = (details: Record<string, unknown>) =>
  new ApiError(400, {
    code: "invalid_request",
    message: "The request is not valid.",
    requestId: "r1",
    details,
  });

describe("importLineErrors", () => {
  test("reads the lines a rejected import names", () => {
    const error = rejected({ errors: [{ line: 3, message: "This line has no input." }] });
    expect(importLineErrors(error)).toEqual([{ line: 3, message: "This line has no input." }]);
  });

  test("skips a malformed entry instead of failing", () => {
    expect(importLineErrors(rejected({ errors: [{ line: "3" }, null] }))).toEqual([]);
  });

  test("an error that is not a rejected import names no lines", () => {
    expect(importLineErrors(new Error("network"))).toEqual([]);
    expect(importLineErrors(rejected({}))).toEqual([]);
  });
});
