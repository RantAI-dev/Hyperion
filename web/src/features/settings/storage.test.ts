import { describe, expect, test } from "bun:test";
import type { TraceExportDestination } from "../../lib/types";
import {
  EMPTY_STORAGE,
  location,
  resolveStorage,
  storageComplete,
  storageOf,
  switchProvider,
} from "./storage";

const stored = (over: Partial<TraceExportDestination>): TraceExportDestination => ({
  id: "d",
  projectId: "p",
  endpoint: "https://s3.ap-southeast-3.amazonaws.com",
  region: "ap-southeast-3",
  bucket: "traces",
  prefix: "",
  credentialHint: "…WXYZ",
  pathStyle: false,
  schedule: "hourly",
  isEnabled: true,
  watermark: "2026-12-11T08:00:00.000Z",
  lastExportedAt: null,
  lastError: null,
  createdAt: "2026-12-11T08:00:00.000Z",
  updatedAt: "2026-12-11T08:00:00.000Z",
  ...over,
});

describe("resolveStorage", () => {
  test("derives the regional endpoint for Amazon S3", () => {
    expect(
      resolveStorage({ ...EMPTY_STORAGE, provider: "aws", region: " ap-southeast-3 " }),
    ).toEqual({
      endpoint: "https://s3.ap-southeast-3.amazonaws.com",
      region: "ap-southeast-3",
      pathStyle: false,
    });
  });

  test("addresses R2 by account with region auto", () => {
    expect(resolveStorage({ ...EMPTY_STORAGE, provider: "r2", account: "ABC123" })).toEqual({
      endpoint: "https://abc123.r2.cloudflarestorage.com",
      region: "auto",
      pathStyle: true,
    });
  });

  test("keeps another service's endpoint without a trailing slash", () => {
    expect(
      resolveStorage({
        ...EMPTY_STORAGE,
        provider: "other",
        endpoint: "http://minio:9000/",
        region: "us-east-1",
        pathStyle: true,
      }),
    ).toEqual({ endpoint: "http://minio:9000", region: "us-east-1", pathStyle: true });
  });
});

describe("storageOf", () => {
  test("reads each provider back from what was stored", () => {
    expect(storageOf(stored({})).provider).toBe("aws");
    expect(storageOf(stored({})).region).toBe("ap-southeast-3");
    expect(
      storageOf(stored({ endpoint: "https://abc123.r2.cloudflarestorage.com", region: "auto" })),
    ).toMatchObject({ provider: "r2", account: "abc123" });
    expect(
      storageOf(stored({ endpoint: "https://storage.googleapis.com", region: "auto" })).provider,
    ).toBe("gcs");
  });

  test("falls back to another service when the stored values do not match a preset", () => {
    // Path-style addressing on an AWS host is a choice the preset would undo.
    expect(storageOf(stored({ pathStyle: true }))).toMatchObject({
      provider: "other",
      endpoint: "https://s3.ap-southeast-3.amazonaws.com",
      pathStyle: true,
    });
  });

  test("round-trips through resolveStorage unchanged", () => {
    for (const d of [
      stored({}),
      stored({
        endpoint: "https://abc123.r2.cloudflarestorage.com",
        region: "auto",
        pathStyle: true,
      }),
      stored({ endpoint: "http://minio:9000", region: "us-east-1", pathStyle: true }),
    ]) {
      expect(resolveStorage(storageOf(d))).toEqual({
        endpoint: d.endpoint,
        region: d.region,
        pathStyle: d.pathStyle,
      });
    }
  });
});

test("storageComplete asks only for what the provider needs", () => {
  expect(storageComplete({ ...EMPTY_STORAGE, provider: "gcs" })).toBe(true);
  expect(storageComplete({ ...EMPTY_STORAGE, provider: "aws" })).toBe(false);
  expect(storageComplete({ ...EMPTY_STORAGE, provider: "other", endpoint: "http://m:9000" })).toBe(
    false,
  );
});

test("location reads like an S3 URI", () => {
  expect(location({ bucket: "traces", prefix: "" })).toBe("s3://traces/");
  expect(location({ bucket: "traces", prefix: "/hyperion/prod/" })).toBe(
    "s3://traces/hyperion/prod/",
  );
});

test("switchProvider carries a complete address over to another service", () => {
  const aws = { ...EMPTY_STORAGE, provider: "aws" as const, region: "ap-southeast-3" };
  expect(switchProvider(aws, "other")).toMatchObject({
    provider: "other",
    endpoint: "https://s3.ap-southeast-3.amazonaws.com",
    region: "ap-southeast-3",
  });
  expect(switchProvider({ ...EMPTY_STORAGE, provider: "r2" }, "other").endpoint).toBe("");
});
