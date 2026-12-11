import type { TraceExportDestination } from "../../lib/types";

export type StorageProvider = "aws" | "r2" | "gcs" | "other";

export const PROVIDERS: [StorageProvider, string][] = [
  ["aws", "Amazon S3"],
  ["r2", "Cloudflare R2"],
  ["gcs", "Google Cloud Storage"],
  ["other", "MinIO or another S3-compatible service"],
];

/** What a person types for each provider; the endpoint is derived wherever the provider fixes it. */
export interface StorageDraft {
  provider: StorageProvider;
  /** AWS region, or any region an S3-compatible service expects. */
  region: string;
  /** Cloudflare account ID, for R2. */
  account: string;
  /** Scheme and host, for another S3-compatible service. */
  endpoint: string;
  /** Bucket in the path instead of the host name, for another S3-compatible service. */
  pathStyle: boolean;
}

export const EMPTY_STORAGE: StorageDraft = {
  provider: "aws",
  region: "",
  account: "",
  endpoint: "",
  pathStyle: true,
};

const AWS = /^https:\/\/s3\.([a-z0-9-]+)\.amazonaws\.com$/;
const R2 = /^https:\/\/([a-f0-9]+)\.r2\.cloudflarestorage\.com$/;
const GCS = "https://storage.googleapis.com";

/**
 * The endpoint, region and addressing the server stores for a draft. R2 and Google Cloud Storage
 * sign with region `auto` and accept the bucket in the path, so only their address varies.
 */
export function resolveStorage(draft: StorageDraft): {
  endpoint: string;
  region: string;
  pathStyle: boolean;
} {
  const region = draft.region.trim();
  switch (draft.provider) {
    case "aws":
      return { endpoint: `https://s3.${region}.amazonaws.com`, region, pathStyle: false };
    case "r2":
      return {
        endpoint: `https://${draft.account.trim().toLowerCase()}.r2.cloudflarestorage.com`,
        region: "auto",
        pathStyle: true,
      };
    case "gcs":
      return { endpoint: GCS, region: "auto", pathStyle: true };
    case "other":
      return {
        endpoint: draft.endpoint.trim().replace(/\/+$/, ""),
        region,
        pathStyle: draft.pathStyle,
      };
  }
}

/** The draft a stored destination reads back as, so editing one shows the provider it is on. */
export function storageOf(destination: TraceExportDestination): StorageDraft {
  const aws = AWS.exec(destination.endpoint);
  if (aws && !destination.pathStyle)
    return { ...EMPTY_STORAGE, provider: "aws", region: aws[1] ?? destination.region };
  const r2 = R2.exec(destination.endpoint);
  if (r2 && destination.region === "auto")
    return { ...EMPTY_STORAGE, provider: "r2", account: r2[1] ?? "" };
  if (destination.endpoint === GCS && destination.region === "auto")
    return { ...EMPTY_STORAGE, provider: "gcs" };
  return {
    provider: "other",
    region: destination.region,
    account: "",
    endpoint: destination.endpoint,
    pathStyle: destination.pathStyle,
  };
}

/**
 * A draft moved to another provider. Moving to "another service" starts from the address the
 * current choice resolves to, so switching an existing bucket to path-style keeps its endpoint.
 */
export function switchProvider(draft: StorageDraft, provider: StorageProvider): StorageDraft {
  if (provider === draft.provider) return draft;
  if (provider === "other" && storageComplete(draft)) {
    const resolved = resolveStorage(draft);
    return { ...draft, provider, endpoint: resolved.endpoint, region: resolved.region };
  }
  return { ...draft, provider };
}

/** Whether every field the chosen provider needs has a value. */
export function storageComplete(draft: StorageDraft): boolean {
  switch (draft.provider) {
    case "aws":
      return draft.region.trim() !== "";
    case "r2":
      return draft.account.trim() !== "";
    case "gcs":
      return true;
    case "other":
      return draft.endpoint.trim() !== "" && draft.region.trim() !== "";
  }
}

/** Where the objects land, as a person would type it: `s3://bucket/prefix/`. */
export function location(destination: Pick<TraceExportDestination, "bucket" | "prefix">): string {
  const prefix = destination.prefix.replace(/^\/+|\/+$/g, "");
  return `s3://${destination.bucket}/${prefix ? `${prefix}/` : ""}`;
}
