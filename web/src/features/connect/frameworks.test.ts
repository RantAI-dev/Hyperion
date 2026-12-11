import { describe, expect, test } from "bun:test";
import { endpointOf, FRAMEWORKS } from "./frameworks";

describe("FRAMEWORKS", () => {
  test("ids are unique, so the picker's radio values are", () => {
    const ids = FRAMEWORKS.map((f) => f.id);
    expect(new Set(ids).size).toBe(ids.length);
  });

  test("every exporter sends to the given endpoint with the ingest key from the environment", () => {
    const endpoint = "https://hyperion.example.com/otlp/v1/traces";
    for (const f of FRAMEWORKS) {
      const code = f.exporter(endpoint);
      expect(code).toContain(`"${endpoint}"`);
      expect(code).toContain("HYPERION_INGEST_KEY");
      expect(code).toContain('"hyperion.target.key"');
    }
  });

  test("every install line installs an OTLP/HTTP exporter", () => {
    for (const f of FRAMEWORKS) {
      expect(f.install).toMatch(/opentelemetry-exporter-otlp-proto-http|exporter-trace-otlp-http/);
    }
  });

  test("every identity snippet names the session and the end user", () => {
    for (const f of FRAMEWORKS) {
      expect(f.identity).toMatch(/session/i);
      expect(f.identity).toMatch(/user/i);
    }
  });
});

describe("endpointOf", () => {
  test("appends the OTLP traces path once", () => {
    expect(endpointOf("https://hyperion.example.com")).toBe(
      "https://hyperion.example.com/otlp/v1/traces",
    );
    expect(endpointOf("http://localhost:8080/")).toBe("http://localhost:8080/otlp/v1/traces");
  });
});

describe("docs pages", () => {
  test("every framework points at a page that exists", async () => {
    for (const f of FRAMEWORKS) {
      const page = Bun.file(new URL(`../../../../docs/integrations/${f.doc}`, import.meta.url));
      expect(await page.exists()).toBe(true);
    }
  });
});
