# Slack and PagerDuty alerts

A breached SLO should page the engineer on call and close the incident the moment the SLO recovers,
without anyone writing glue between Hyperion and the paging tool. An **alert channel** is a project's
destination for the events it already emits for webhooks: a Slack incoming webhook, or a PagerDuty
Events API v2 routing key. Hyperion sends the message itself, records whether it was accepted, and
shows a channel that stopped working.

Nothing needs to be installed beside Hyperion. The endpoints are configuration, and the defaults are
the production ones: `https://hooks.slack.com` and `https://hooks.slack-gov.com` for Slack, and
`https://events.pagerduty.com/v2/enqueue` (US) or `https://events.eu.pagerduty.com/v2/enqueue` (EU)
for PagerDuty. See [`docs/configuration.md`](../configuration.md) for every variable.

## The events a channel carries

| Event | Slack | PagerDuty | What PagerDuty receives |
|---|---|---|---|
| `slo.breached` | yes | yes | `trigger`, severity `critical`, key `hyperion-slo-alert-{alertId}` |
| `slo.recovered` | yes | yes | `resolve` with the same key, so the incident closes itself |
| `run.regressed` | yes | yes | `trigger`, severity `error`, key `hyperion-run-regressed-{runId}` |
| `redteam.finding_found` | yes | when the worst finding is `high` or `critical` | `trigger`, severity follows the finding, key `hyperion-redteam-scan-{scanId}` |
| `run.completed` | yes | no | not an incident |
| `feedback.received` | yes | no | not an incident |

Asking a PagerDuty channel for an event it does not carry is `400 invalid_request` at
`/eventTypes/<n>`. A PagerDuty channel subscribed to findings still sends nothing for a scan whose
worst finding is `medium` or `low`; that is a normal delivery, not a failure.

## Slack

1. In Slack, create an incoming webhook for the channel that should receive alerts
   (*Apps → Incoming Webhooks → Add New Webhook to Workspace*). Copy the URL; it looks like
   `https://hooks.slack.com/services/<workspace>/<channel>/<token>`; copy it from Slack rather than
   typing it.
2. Create the channel:

   ```bash
   curl -X POST "$HYPERION_URL/v1/projects/$PROJECT_ID/alert-channels" \
     -H "Authorization: Bearer $TOKEN" \
     -H "Content-Type: application/json" \
     -d '{
       "kind": "slack",
       "name": "On call",
       "url": "https://hooks.slack.com/services/<workspace>/<channel>/<token>",
       "eventTypes": ["slo.breached", "slo.recovered", "run.regressed"]
     }'
   ```

   The reply carries the channel with `hint` = `hooks.slack.com/…XXXX`. The URL itself is encrypted
   at rest and is never returned again.

3. Send a test message and confirm the channel receives it:

   ```bash
   curl -X POST "$HYPERION_URL/v1/projects/$PROJECT_ID/alert-channels/$CHANNEL_ID/test" \
     -H "Authorization: Bearer $TOKEN"
   # {"isAccepted":true,"statusCode":200}
   ```

A real message is Block Kit: a one-line summary, the facts of the event (an SLO's value against its
objective, a run's pass rate and gate result, a finding's severity and plugin), and an **Open in
Hyperion** button when `HYPERION_PUBLIC_URL` is set. The plain-text `text` field carries the same
summary, so a notification preview is readable.

## PagerDuty

1. In PagerDuty, create (or choose) a service and add an **Events API V2** integration. Copy the
   integration key: 32 characters.
2. Create the channel with that key and the region the service lives in:

   ```bash
   curl -X POST "$HYPERION_URL/v1/projects/$PROJECT_ID/alert-channels" \
     -H "Authorization: Bearer $TOKEN" \
     -H "Content-Type: application/json" \
     -d '{
       "kind": "pagerduty",
       "name": "Paging",
       "routingKey": "0123456789abcdef0123456789abcdef",
       "region": "eu",
       "eventTypes": ["slo.breached", "slo.recovered", "redteam.finding_found"]
     }'
   ```

   The reply carries `hint` = `…cdef`, never the key.

3. Send a test alert; it appears on the service and is resolved at once by the `resolve` the same
   request sends, because every test uses the key `hyperion-test-{channelId}`.

```bash
curl -X POST "$HYPERION_URL/v1/projects/$PROJECT_ID/alert-channels/$CHANNEL_ID/test" \
  -H "Authorization: Bearer $TOKEN"
# {"isAccepted":true,"statusCode":202}
```

An SLO that breaches opens one incident, and the recovery that follows resolves exactly that
incident: both events carry `dedup_key` `hyperion-slo-alert-{alertId}`, so PagerDuty closes it without
a second page. A run that regressed pages once per run, and a red-team scan pages once per scan.

## When a delivery fails

Delivery is a job, so the worker owns the retry:

- a network error, a timeout, a 429 or a 5xx is retried with back-off; a 429's `Retry-After` becomes
  the next attempt's delay;
- any other 4xx stops the job — another attempt would get the same answer;
- an address the egress policy refuses stops the job without calling it.

After every attempt the channel's `lastDeliveryAt`, `lastDeliveryStatus` (`succeeded` or `failed`) and
`lastDeliveryError` are updated. `lastDeliveryError` is fixed text naming the reason and, when there was one, the
HTTP status — never the provider's response body, which may quote the message. A channel that shows
`failed` is the alert to investigate: the webhook was revoked, the routing key was rotated, or the
service was deleted.

A delivery needs a worker that claims the `alert_delivery` job kind; `HYPERION_WORKER_KINDS` narrows
that list, and an unset value runs every kind.

## Trying it without leaving the machine

Point the Slack origins at a local catcher, allow private addresses, and create a Slack channel
whose URL is on that catcher:

```bash
# A catcher that prints each request body.
python3 -c 'from http.server import BaseHTTPRequestHandler, HTTPServer
class H(BaseHTTPRequestHandler):
    def do_POST(self):
        print(self.rfile.read(int(self.headers["content-length"])).decode())
        self.send_response(200); self.end_headers()
HTTPServer(("127.0.0.1", 8099), H).serve_forever()' &

export HYPERION_SLACK_WEBHOOK_BASE_URLS=http://127.0.0.1:8099
export HYPERION_ALLOW_PRIVATE_NETWORKS=true
export HYPERION_PUBLIC_URL=http://localhost:8080
```

Create a channel with `"url": "http://127.0.0.1:8099/services/T0/B0/test"` and either test it or let
an SLO breach deliver to it. Nothing but the configuration differs from production.
