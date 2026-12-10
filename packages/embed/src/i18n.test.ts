import { describe, expect, test } from "bun:test";
import { resolveLocale, t } from "./i18n";

describe("i18n", () => {
  test("resolves regional and legacy Indonesian tags, everything else to English", () => {
    expect(resolveLocale("id-ID")).toBe("id");
    expect(resolveLocale("in")).toBe("id");
    expect(resolveLocale("ID")).toBe("id");
    expect(resolveLocale("en-GB")).toBe("en");
    expect(resolveLocale("ms")).toBe("en");
    expect(resolveLocale(undefined)).toBe("en");
  });

  test("fills variables and leaves unknown ones visible", () => {
    expect(t("en", "worse", { count: 2 })).toBe("2 worse");
    expect(t("id", "worse", { count: 2 })).toBe("2 memburuk");
    expect(t("en", "worse")).toBe("{count} worse");
  });
});
