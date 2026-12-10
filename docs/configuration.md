# Configuration

Every setting is read from the environment once at startup into one typed value. A missing or
invalid variable stops the process with a message that names the variable; a value is never echoed.
The server is `hyperion-api`; the worker and the CLI read their own settings.

Names are `SCREAMING_SNAKE_CASE`, the unit is in a name that has one, and booleans are exactly
`true` or `false`.

## Server

| Variable | Default | Meaning |
|---|---|---|
| `HYPERION_DATABASE_URL` | — (required) | Postgres URL the server connects with. It opens an owner pool for migrations and an app pool that `SET ROLE hyperion_app`, so row-level security applies to every request. The role exists once the migrations have run. |
| `HYPERION_LISTEN` | `0.0.0.0:8080` | The `host:port` to bind. `127.0.0.1:8080` keeps the server on the loopback interface; `0.0.0.0:8080` accepts traffic on every interface. |
| `HYPERION_PUBLIC_URL` | — (unset) | The URL people reach this instance at, such as `https://hyperion.example.com`. Must start with `http://` or `https://`. Reserved for absolute links in responses and emails; the current routes do not yet build any. |
| `HYPERION_ENCRYPTION_KEY` | — (required) | Base64 of exactly 32 bytes (standard or URL-safe alphabet, padding optional), for example `openssl rand -base64 32`. AES-256-GCM encrypts project secrets and embed key secrets with it. The server refuses to start without it and never prints it. |
| `HYPERION_OPEN_SIGNUP` | `false` | `true` lets anyone create an account. `false` allows only the first account on an empty instance; everyone else needs an invitation (`POST /v1/orgs/{orgId}/members`) or the closed-instance error. |
| `HYPERION_COOKIE_SECURE` | `true` | Adds `Secure` to the `hyperion_session` cookie. Keep it `true` behind HTTPS; set `false` only for local development over plain HTTP, where the browser would otherwise drop the cookie. |
| `HYPERION_TRUST_PROXY` | `false` | `true` makes the login throttle read the client address from the first `X-Forwarded-For` entry. Set it only behind a proxy that overwrites that header; otherwise a caller chooses its own address. `false` uses the socket address. |
| `HYPERION_WEB_DIR` | — (unset) | Directory holding the built web app (`web/dist`). Served at `/`, with `index.html` as the fallback for client-side routes that are not under `/v1` or `/otlp`. Unset means the server serves no web app and unknown paths answer the JSON `404`. |
| `HYPERION_EMBED_DIR` | — (unset) | Directory holding the built embed bundle (`packages/embed/dist`). `GET /embed/hyperion.js` serves `hyperion.js` from it with `Cache-Control: public, max-age=300` and an ETag. Unset means that route is a JSON `404`. |
| `HYPERION_MAX_BODY_BYTES` | `10485760` (10 MiB) | Largest accepted request body, in bytes, across every route. A larger body is `413 payload_too_large`. Accepts `1` to `1073741824`. |
| `HYPERION_ALLOW_INSECURE_WEBHOOKS` | `false` | `true` lets a webhook use `http://` as well as `https://`. Keep it `false` on an instance reachable from the internet: a signing secret would travel in clear text. |
| `HYPERION_ALLOW_PRIVATE_NETWORKS` | `false` | `true` lets a target, judge or playground call, and a webhook or judge base URL, resolve to a private, loopback or link-local address, including the names `localhost`, `*.localhost`, `*.local` and `*.internal`. Keep it `false` for hosted instances; a self-hosted instance whose agents live on its own network sets it. Metadata and link-local addresses stay blocked either way. |

## Behaviour that does not have a variable

- **Request timeout** is 30 seconds. A request still running after that answers `504 timeout`; the
  handler's transaction rolls back.
- **Playground target timeout** is 25 seconds at the adapter, inside the 30-second server timeout, so
  the adapter gives up first and answers `504 timeout` instead of a call being cut off upstream while
  it is still running and billing. A playground also makes at most 60 calls per project per minute.
- **Session lifetime** is 30 days, slid forward at most once a day on use.
- **Login throttle** is 10 failures per email and 50 per client address, each per 15 minutes, kept in
  memory for the process that served the attempts. A restart forgets the failures; a deployment with
  several server processes throttles per process. The address comes from the socket, or from
  `X-Forwarded-For` when `HYPERION_TRUST_PROXY=true`.
- **API keys** are `hyp_sk_` followed by 32 base62 characters, stored as SHA-256 plus a display
  prefix. `last_used_at` is written at most once a minute.
- **Embed tokens** are HS256 JWTs signed with an embed key secret, valid for at most one hour, with
  30 seconds of clock leeway.

## Starting a new instance

1. Apply the migrations with the owner URL. The `hyperion migrate` subcommand belongs to the CLI
   slice; until it lands, apply `migrations/*.sql` in order with `psql`. This also creates the
   `hyperion_app` role the server switches to.
2. Set `HYPERION_DATABASE_URL` and `HYPERION_ENCRYPTION_KEY`, then start the server (`hyperion
   serve --with-worker` once the CLI slice lands; `hyperion_api::serve` is the entry point).
3. Open the instance and create the first account. The first user is the instance admin and owns
   the first organisation.
