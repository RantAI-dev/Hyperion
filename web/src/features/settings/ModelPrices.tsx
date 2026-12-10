import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Plus, X } from "lucide-react";
import { useState } from "react";
import { ErrorCallout, SkeletonRows } from "../../components/Feedback";
import { Section } from "../../components/Page";
import { useToast } from "../../components/Toast";
import { ApiError, api } from "../../lib/api";
import type { ModelPrice } from "../../lib/types";
import { type DraftPrice, draftProblem, fromDraft, toDraft } from "./priceDraft";

const PATH = "/v1/admin/model-prices";
const KEY = ["model-prices"];

/**
 * The instance's price list. Every organisation shares it, so only an instance admin sees it. The
 * API replaces the whole table, so the page edits a draft and saves it in one request.
 */
export function ModelPrices() {
  const prices = useQuery({
    queryKey: KEY,
    queryFn: () => api.get<{ data: ModelPrice[] }>(PATH),
  });
  return (
    <Section
      title="Model prices"
      description="What a million tokens costs, per model. Runs, traces and the playground use these prices on every organisation of this instance. A model with no price here shows its cost as unknown."
    >
      {prices.isPending ? (
        <SkeletonRows rows={6} />
      ) : prices.isError ? (
        <ErrorCallout error={prices.error} retry={() => prices.refetch()} />
      ) : (
        <PriceEditor key={prices.dataUpdatedAt} stored={prices.data.data} />
      )}
    </Section>
  );
}

function PriceEditor({ stored }: { stored: ModelPrice[] }) {
  const client = useQueryClient();
  const toast = useToast();
  // The API returns longest prefix first, its match order; a person reads by provider and name.
  const [initial] = useState(() =>
    [...stored]
      .sort(
        (a, b) =>
          a.provider.localeCompare(b.provider) || a.modelPrefix.localeCompare(b.modelPrefix),
      )
      .map((price) => toDraft(price)),
  );
  const [rows, setRows] = useState<DraftPrice[]>(initial);
  const save = useMutation({
    mutationFn: () => api.put<{ data: ModelPrice[] }>(PATH, { prices: rows.map(fromDraft) }),
    onSuccess: (saved) => {
      client.setQueryData(KEY, saved);
      toast("Prices saved");
    },
  });

  const isDirty = JSON.stringify(rows.map(fromDraft)) !== JSON.stringify(initial.map(fromDraft));
  const problems = rows.map((row, index) => draftProblem(row, rows.slice(0, index)));
  const firstProblem = problems.findIndex((p) => p !== null);
  const err = save.error instanceof ApiError ? save.error : null;
  const serverProblem = (index: number, field: string) =>
    err?.fieldErrors.find(
      (e) => e.field === `/prices/${index}/${field}` || e.field === `/prices/${index}`,
    )?.message;
  const edit = (index: number, patch: Partial<DraftPrice>) =>
    setRows((all) => all.map((row, i) => (i === index ? { ...row, ...patch } : row)));

  return (
    <form
      className="prices"
      autoComplete="off"
      onSubmit={(e) => {
        e.preventDefault();
        save.mutate();
      }}
    >
      {save.error && !(err && err.fieldErrors.length > 0) ? (
        <ErrorCallout error={save.error} />
      ) : null}
      {rows.length === 0 ? (
        <p className="faint">
          No prices. Every model call costs an unknown amount until you add the models your agents
          and judges use.
        </p>
      ) : (
        <div className="table-wrap">
          <table className="table prices-table">
            <thead>
              <tr>
                <th scope="col">Provider</th>
                <th scope="col">Model name starts with</th>
                <th scope="col" className="num">
                  Input, $ per 1M tokens
                </th>
                <th scope="col" className="num">
                  Output, $ per 1M tokens
                </th>
                <th scope="col">
                  <span className="visually-hidden">Remove</span>
                </th>
              </tr>
            </thead>
            <tbody>
              {rows.map((row, index) => {
                const rowName = row.modelPrefix || `row ${index + 1}`;
                const problem =
                  serverProblem(index, "modelPrefix") ?? serverProblem(index, "provider");
                return (
                  <tr key={row.id} aria-invalid={problem ? true : undefined}>
                    <td>
                      <input
                        className="input"
                        aria-label={`Provider of ${rowName}`}
                        aria-invalid={serverProblem(index, "provider") ? true : undefined}
                        value={row.provider}
                        placeholder="openai"
                        maxLength={60}
                        onChange={(e) => edit(index, { provider: e.target.value })}
                      />
                    </td>
                    <td>
                      <input
                        className="input data"
                        aria-label={`Model prefix, ${rowName}`}
                        aria-invalid={serverProblem(index, "modelPrefix") ? true : undefined}
                        value={row.modelPrefix}
                        placeholder="gpt-4o-mini"
                        maxLength={120}
                        onChange={(e) => edit(index, { modelPrefix: e.target.value })}
                      />
                      {problem ? <span className="field-error">{problem}</span> : null}
                    </td>
                    <td className="num">
                      <input
                        className="input data num"
                        aria-label={`Input price of ${rowName}, dollars per million tokens`}
                        inputMode="decimal"
                        value={row.input}
                        placeholder="0.15"
                        onChange={(e) => edit(index, { input: e.target.value })}
                      />
                    </td>
                    <td className="num">
                      <input
                        className="input data num"
                        aria-label={`Output price of ${rowName}, dollars per million tokens`}
                        inputMode="decimal"
                        value={row.output}
                        placeholder="0.60"
                        onChange={(e) => edit(index, { output: e.target.value })}
                      />
                    </td>
                    <td>
                      <button
                        type="button"
                        className="icon-btn"
                        aria-label={`Remove ${rowName}`}
                        onClick={() => setRows((all) => all.filter((_, i) => i !== index))}
                      >
                        <X size={14} />
                      </button>
                    </td>
                  </tr>
                );
              })}
            </tbody>
          </table>
        </div>
      )}
      <p className="faint prices-rule">
        A model takes the price of the longest prefix its name starts with, so{" "}
        <code>gpt-4o-mini-2024</code> takes the <code>gpt-4o-mini</code> price, not the{" "}
        <code>gpt-4o</code> one.
      </p>
      <div className="form-actions prices-actions">
        <button
          type="button"
          className="btn"
          onClick={() =>
            setRows((all) => [
              ...all,
              toDraft(
                {
                  provider: "",
                  modelPrefix: "",
                  inputMicroUsdPerMtok: 0,
                  outputMicroUsdPerMtok: 0,
                },
                true,
              ),
            ])
          }
        >
          <Plus size={14} /> Add a model
        </button>
        <span className="prices-save">
          {firstProblem !== -1 ? <span className="faint">{problems[firstProblem]}</span> : null}
          {isDirty ? (
            <button
              type="button"
              className="btn btn-ghost"
              disabled={save.isPending}
              onClick={() => {
                setRows(initial);
                save.reset();
              }}
            >
              Discard changes
            </button>
          ) : null}
          <button
            type="submit"
            className="btn btn-primary"
            data-loading={save.isPending}
            disabled={save.isPending || !isDirty || firstProblem !== -1}
          >
            Save prices
          </button>
        </span>
      </div>
    </form>
  );
}
