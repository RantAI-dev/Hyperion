import { keepPreviousData, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useNavigate } from "@tanstack/react-router";
import { FileUp } from "lucide-react";
import { useRef, useState } from "react";
import { useTopbar } from "../../app/Shell";
import { ErrorCallout } from "../../components/Feedback";
import { Field } from "../../components/Field";
import { PageHead } from "../../components/Page";
import { ApiError, api } from "../../lib/api";
import { count, slug } from "../../lib/format";
import { useDebounced, useProjectId } from "../../lib/hooks";
import type { Suite, SuiteImport, Target } from "../../lib/types";

type Format = "promptfoo" | "deepeval";

const FORMATS: readonly (readonly [Format, string, string])[] = [
  ["promptfoo", "promptfoo", "A promptfooconfig.yaml with tests and assertions."],
  ["deepeval", "DeepEval", "A dataset of test cases exported as JSON."],
];

/** The format a file name suggests: promptfoo writes YAML, DeepEval exports JSON. */
function formatOf(name: string): Format | null {
  if (/\.ya?ml$/i.test(name)) return "promptfoo";
  if (/\.json$/i.test(name)) return "deepeval";
  return null;
}

function keyOf(name: string): string {
  const stem = name.replace(/\.[^.]+$/, "").replace(/^promptfooconfig$/i, "promptfoo-tests");
  return slug(stem) || "imported-suite";
}

export function ImportSuitePage() {
  const projectId = useProjectId();
  const base = `/p/${projectId}`;
  const navigate = useNavigate();
  const client = useQueryClient();
  const fileInput = useRef<HTMLInputElement>(null);
  const [format, setFormat] = useState<Format>("promptfoo");
  const [fileName, setFileName] = useState<string | null>(null);
  const [source, setSource] = useState("");
  const [key, setKey] = useState("");
  const [level, setLevel] = useState<"agent" | "org">("org");
  const [targetKey, setTargetKey] = useState("");
  const [isReplacing, setReplacing] = useState(false);
  const [readError, setReadError] = useState<string | null>(null);
  useTopbar([{ label: "Suites", to: `${base}/suites` }, { label: "Import tests" }]);

  const targets = useQuery({
    queryKey: ["targets-all", projectId],
    queryFn: () => api.get<{ data: Target[] }>(`/v1/projects/${projectId}/targets`, { limit: 200 }),
  });
  const request = useDebounced({ format, source, key });
  const isReady = request.source.trim() !== "" && /^[a-z][a-z0-9-]*$/.test(request.key);
  const preview = useQuery({
    queryKey: ["suite-import", projectId, request],
    queryFn: () => api.post<SuiteImport>(`/v1/projects/${projectId}/suites/import`, request),
    enabled: isReady,
    placeholderData: keepPreviousData,
    retry: false,
  });
  const save = useMutation({
    mutationFn: (yaml: string) => {
      // `source=ui`: an import made here is edited here, not pushed from a repository.
      const query =
        level === "agent"
          ? `?source=ui&level=agent&targetKey=${encodeURIComponent(targetKey)}`
          : "?source=ui&level=org";
      return api.put<{ suite: Suite }>(
        `/v1/projects/${projectId}/suites/by-key/${encodeURIComponent(key)}/source${query}`,
        yaml,
      );
    },
    onSuccess: ({ suite }) => {
      client.invalidateQueries({ queryKey: ["suites", projectId] });
      navigate({ to: `${base}/suites/${suite.id}` });
    },
  });

  const readFile = async (file: File) => {
    setReadError(null);
    if (file.size > 2_000_000) {
      setReadError("This file is over 2 MB. Split it, or import it with hyperion import.");
      return;
    }
    const guessed = formatOf(file.name);
    if (guessed) setFormat(guessed);
    setFileName(file.name);
    setSource(await file.text());
    setKey((current) => current || keyOf(file.name));
    setReplacing(false);
  };

  const previewError = preview.error instanceof ApiError ? preview.error : null;
  const result = preview.data;
  const isCurrent = preview.isSuccess && !preview.isFetching;
  const existing = result?.existingSuite ?? null;
  const canSave =
    isCurrent &&
    result !== undefined &&
    result.caseCount > 0 &&
    (existing === null || isReplacing) &&
    (level === "org" || targetKey !== "");

  return (
    <div className="form-page">
      <PageHead
        title="Import tests"
        description="Bring a promptfoo or DeepEval test file into Hyperion. You see every converted case, and what could not come across, before anything is saved."
      />
      <form
        className="form-grid"
        onSubmit={(e) => {
          e.preventDefault();
          if (canSave && result) save.mutate(result.source);
        }}
      >
        <fieldset className="choice">
          <legend className="field-label">The file comes from</legend>
          {FORMATS.map(([id, title, detail]) => (
            <label key={id} className="choice-option" data-checked={format === id}>
              <input type="radio" checked={format === id} onChange={() => setFormat(id)} />
              <span>
                <strong>{title}</strong>
                <span className="muted">{detail}</span>
              </span>
            </label>
          ))}
        </fieldset>

        <div className="import-file">
          <input
            ref={fileInput}
            type="file"
            accept=".yaml,.yml,.json,application/json,text/yaml"
            className="visually-hidden"
            aria-label="Choose a promptfoo or DeepEval file"
            onChange={(e) => {
              const f = e.target.files?.[0];
              if (f) void readFile(f);
              e.target.value = "";
            }}
          />
          <button type="button" className="btn" onClick={() => fileInput.current?.click()}>
            <FileUp size={14} /> {fileName ? "Choose another file" : "Choose a file"}
          </button>
          <span className={fileName ? "data" : "faint"}>{fileName ?? "No file chosen."}</span>
          {readError ? <span className="field-error">{readError}</span> : null}
        </div>
        <details className="disclosure">
          <summary>Paste the file instead</summary>
          <textarea
            className="textarea data"
            rows={10}
            aria-label="File contents"
            value={source}
            onChange={(e) => {
              setSource(e.target.value);
              setFileName(null);
            }}
          />
        </details>

        <div className="form-row">
          <Field
            label="Suite key"
            hint="Lower-case letters, digits and dashes. Your CI pushes to the suite by this key."
            error={previewError?.fieldError("key")}
          >
            {(p) => (
              <input
                {...p}
                className="input data"
                value={key}
                onChange={(e) => {
                  setKey(e.target.value);
                  setReplacing(false);
                }}
              />
            )}
          </Field>
          <Field label="Who it applies to">
            {(p) => (
              <select
                {...p}
                className="select"
                value={level === "org" ? "" : targetKey}
                onChange={(e) => {
                  setLevel(e.target.value ? "agent" : "org");
                  setTargetKey(e.target.value);
                }}
              >
                <option value="">The whole organisation</option>
                {(targets.data?.data ?? []).map((t) => (
                  <option key={t.id} value={t.key}>
                    {t.name} only
                  </option>
                ))}
              </select>
            )}
          </Field>
        </div>

        <ImportPreview
          isReady={isReady}
          isFetching={preview.isFetching}
          error={preview.error}
          result={result}
        />

        {existing && isCurrent ? (
          <label className="callout import-replace" data-tone="warn">
            <input
              type="checkbox"
              checked={isReplacing}
              onChange={(e) => setReplacing(e.target.checked)}
            />
            <span>
              A suite with the key <code>{key}</code> already exists. Replace its cases with these{" "}
              {count(result?.caseCount)}.
            </span>
          </label>
        ) : null}

        {save.error ? <ErrorCallout error={save.error} /> : null}
        <div className="form-actions">
          <button
            type="submit"
            className="btn btn-primary"
            data-loading={save.isPending}
            disabled={!canSave || save.isPending}
          >
            {existing
              ? "Replace the cases"
              : `Create the suite${result ? ` with ${count(result.caseCount)} ${result.caseCount === 1 ? "case" : "cases"}` : ""}`}
          </button>
        </div>
      </form>
    </div>
  );
}

function ImportPreview({
  isReady,
  isFetching,
  error,
  result,
}: {
  isReady: boolean;
  isFetching: boolean;
  error: unknown;
  result: SuiteImport | undefined;
}) {
  if (!isReady) {
    return <p className="faint">Choose a file and a key to see the converted cases.</p>;
  }
  if (error) {
    const message =
      error instanceof ApiError ? (error.fieldError("source") ?? error.message) : null;
    return message ? (
      <div className="callout" data-tone="error" role="alert">
        <p>{message}</p>
      </div>
    ) : (
      <ErrorCallout error={error} />
    );
  }
  if (!result)
    return (
      <p className="faint" aria-live="polite">
        Converting…
      </p>
    );
  return (
    <section className="import-preview" aria-live="polite" aria-busy={isFetching}>
      <p>
        <strong>
          {count(result.caseCount)} {result.caseCount === 1 ? "case" : "cases"}
        </strong>{" "}
        converted
        {result.warnings.length === 0
          ? ", with every assertion carried over."
          : `, with ${count(result.warnings.length)} ${result.warnings.length === 1 ? "note" : "notes"} on checks that changed or were left out.`}
      </p>
      {result.warnings.length > 0 ? (
        <ul className="import-warnings">
          {result.warnings.map((w) => (
            <li key={`${w.path}:${w.message}`}>
              <code>{w.path}</code> {w.message}
            </li>
          ))}
        </ul>
      ) : null}
      <details className="disclosure">
        <summary>The suite as Hyperion YAML</summary>
        <pre className="code">{result.source}</pre>
      </details>
    </section>
  );
}
