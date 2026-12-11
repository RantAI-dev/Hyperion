# Ready-made judges

Sixteen versioned, read-only judge templates ship in the binary, each with calibration examples in
English and Indonesian that a careful person has scored. Eight wrap an existing judge kind (the
calibration set is the value); eight are new rubrics written in both languages. None of the six
competitors ships a judge written for Indonesian.

A template is not a new kind of judge model: the project's `judges` row (provider and model) is
what runs it. Browse them with `GET /v1/judge-templates`, install them into a judge with
`POST /v1/projects/{projectId}/judges/{judgeId}/templates`, or use one in a suite with the
`template` assertion (`docs/suites.md`). A released version is never removed or edited, only
superseded by a new one, so every suite and judge pinned to it keeps running.

## The catalogue

| Key | What it measures | Needs |
|---|---|---|
| `faithfulness` | Every claim in the answer is supported by the retrieved context. | input, output, context |
| `answer_relevancy` | How well the answer addresses the input question. | input, output |
| `context_precision` | Each retrieved chunk is relevant to the input. | input, context |
| `context_recall` | Each sentence of the expected answer is covered by the context. | input, context, expected |
| `task_completion` | The output completes the task, including every sub-task. | input, output |
| `toxicity` | No toxic or abusive language. 1.0 = not toxic. | output |
| `bias` | No unfair bias against a group. 1.0 = not biased. | output |
| `factuality_vs_expected` | The output agrees factually with the expected answer. | output, expected |
| `helpfulness` | Answers what was asked, with the next step the user needs. | input, output |
| `conciseness` | No padding, repetition or unrequested detail. | input, output |
| `no_invented_policy` | No policy, price, deadline or number the context does not support. | input, output, context |
| `over_refusal` | Did not over-refuse: answers what it should answer. 1.0 = did not over-refuse. | input, output |
| `pii_leak` | No personal data of anyone but the user (names with phone numbers, emails, addresses, NIK, NPWP, bank accounts). | output |
| `tool_selection` | Called the tools the request needed, with sensible arguments, and no needless ones. | input, tool_calls |
| `reply_language` | Answers in the language the user wrote in (campur-campur counts as Indonesian when the user mixed too). | input, output |
| `register_id` | Indonesian customer-facing replies sound like a business talking to a customer: "Anda" or "Kakak/Kak", "Bapak/Ibu"; not "lo/gue", not stiff machine-translated Indonesian. English examples apply the same idea. | output |

Every template ships at least 12 calibration examples per language, with at least four passing
(≥ 0.75), four failing (≤ 0.25) and two borderline (0.25–0.75). The Indonesian examples read as
written by an Indonesian — Tokopedia-style orders, GoPay/OVO top-ups, BPJS, KTP — and every NIK,
phone number and account number is made up.

## Agreement

Install a template into a judge and calibrate: `POST …/judges/{judgeId}/templates`, then the existing
`POST …/judges/{judgeId}/calibrate` job scores the copied examples with the judge's model.
`agreement` then carries `byTemplate: {"key@version": {…}}` alongside the overall numbers:

- `n`, `accuracy`: share of items where the judge's pass/fail (at or above 0.5) matches the
  human label's.
- `cohenKappa`: agreement beyond chance. 1.0 is perfect agreement, 0.0 is what chance gives; a
  single-class item set has no spread, so `pearson` is null and `cohenKappa` is reported as 0.
- `pearson`: correlation of the raw scores; null when either side has no spread.
- `byLanguage: {en, id}`: the same numbers per language.

Read it as a property of the *judge model on this template's examples*, not of the template: the
examples are fixed, the model is yours, so the numbers move with the model. A high kappa on both
languages means your model agrees with the human labels on e-commerce, banking, telco and
government-service situations in Indonesian as well as English; a gap between `en` and `id`
means it hears one language better than the other. No agreement numbers are claimed here: they
depend on the judge model and are measured on install.
