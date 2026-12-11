# Deploying Hyperion

Hyperion runs as one image with two processes: `hyperion serve` for the API and the web app and
`hyperion worker` for the job queue and the scheduled work. Postgres is the only required external
service. The Helm chart in `deploy/helm/hyperion` runs both processes as separate Deployments and
can create an evaluation-only Postgres.

The chart is the supported path. `compose.yaml` remains the quick local run.

## Before you install

You need:

- A Kubernetes cluster (1.25 or later) and Helm 3.8 or later;
- Postgres 16 or later reachable from the cluster, with a user that may create tables and roles
  (the connection user is the owner; the process switches to `hyperion_app` for requests);
- An encryption key: 64 hex characters (`openssl rand -hex 32`) or base64 of exactly 32 bytes
  (`openssl rand -base64 32`). Keep a copy outside the cluster.

The first account becomes the instance admin. Set `config.openSignup` to `false` (the default) and
create that account before exposing the instance.

## Install with an external Postgres

Create the two Secrets first. The chart does not require them to be created by Helm, and the
encryption key must survive `helm upgrade --install`:

```bash
kubectl create namespace hyperion

kubectl -n hyperion create secret generic hyperion-database \
  --from-literal=database-url='postgres://hyperion:CHANGE_ME@db.example.com:5432/hyperion'

kubectl -n hyperion create secret generic hyperion-encryption \
  --from-literal=encryption-key="$(openssl rand -hex 32)"

helm upgrade --install hyperion deploy/helm/hyperion \
  --namespace hyperion \
  --set database.existingSecret=hyperion-database \
  --set database.url= \
  --set encryption.existingSecret=hyperion-encryption \
  --set config.publicUrl=https://hyperion.example.com
```

`values-production.yaml` is the same install as a file, with an ingress, three API replicas and a
NetworkPolicy. Use it as the starting point for a real instance:

```bash
helm upgrade --install hyperion deploy/helm/hyperion \
  --namespace hyperion -f deploy/helm/hyperion/values-production.yaml
```

The migration Job runs once per release. When both Secrets already exist it is a `pre-install` and
`pre-upgrade` hook, so the new schema is in place before the new pods start. When the chart creates
the database or encryption Secret, the first install uses `post-install`, because a `pre-install`
hook runs before those Secrets exist; upgrades are still `pre-upgrade`. Migrations are forward-only.
The API also runs migrations at startup, so a release is not blocked if the hook is disabled, but
the hook is what makes "schema once per release" visible in `kubectl get jobs`.

### With the bundled evaluation Postgres

`database.bundled.enabled=true` creates one Postgres StatefulSet, one volume and one Secret. It is
for a demo or a test cluster. It has no replica, no backup and no failover; do not run it for a real
instance.

```bash
helm upgrade --install hyperion deploy/helm/hyperion \
  --namespace hyperion \
  --set database.url= \
  --set database.bundled.enabled=true \
  --set config.publicUrl=http://localhost:8080
```

With the bundled database the migration Job is a `post-install` hook, because a `pre-install` hook
runs before the StatefulSet exists. The Job waits for `pg_isready` and then migrates.

## Values reference

The comments in `deploy/helm/hyperion/values.yaml` are the reference. The groups are:

| Group | What it controls |
|---|---|
| `image` | Repository (`ghcr.io/rantai-dev/hyperion`, published with every release), tag (defaults to the chart's `appVersion`) and pull policy of the one image. |
| `replicaCount`, `workerReplicaCount` | API and worker replicas. The job queue uses `FOR UPDATE SKIP LOCKED`, so several workers are safe. |
| `database.url`, `database.existingSecret`, `database.secretKey` | The Postgres URL, or a Secret that carries it. The URL is always mounted from a Secret. |
| `database.bundled` | The evaluation-only Postgres, off by default. |
| `encryption.existingSecret`, `encryption.secretKey`, `encryption.value` | The key Secret. With no `existingSecret` the chart creates one and reuses it through `lookup`; `value` sets it explicitly. |
| `service`, `ingress`, `networkPolicy` | Exposure. Ingress is off by default; the NetworkPolicy is off by default and, when on, leaves egress open so targets, judges, webhooks and S3 exports work. |
| `config` | Non-secret settings from `docs/configuration.md`: public URL, cookie security, sign-up, proxy trust, body limits, egress policy, worker concurrency and retention. |
| `api.extraEnv`, `api.extraEnvFrom`, `worker.extraEnv`, `worker.extraEnvFrom` | Anything else, such as provider keys from a Secret. Never commit a secret in a values file. |
| `resources`, `workerResources`, `securityContext`, `containerSecurityContext` | Sizing and the non-root, read-only-root-filesystem defaults. `/data` is an `emptyDir`. |
| `pdb` | A PodDisruptionBudget for the API (`minAvailable`) and the worker (`maxUnavailable`). |
| `migrate` | The migration Job's retry and deadline settings. |

The API listens on `8080` inside the pod; the Service and the probes use that port.

Scheduled trace export stores a project's traces in an S3-compatible bucket. The credentials are
long-lived access key ids and secrets stored encrypted; temporary STS credentials are not supported
(no `x-amz-security-token` is sent). Add a bucket lifecycle rule that aborts incomplete multipart
uploads after one day, so an interrupted export cannot accumulate hidden parts:

```json
{
  "Rules": [
    {
      "ID": "abort-incomplete-multipart",
      "Status": "Enabled",
      "Filter": { "Prefix": "" },
      "AbortIncompleteMultipartUpload": { "DaysAfterInitiation": 1 }
    }
  ]
}
```

## Backup

The database and the encryption key are one backup. A dump without the key restores rows whose
secrets can never be read again; a key without the dump restores nothing.

With the bundled Postgres:

```bash
kubectl -n hyperion exec statefulset/hyperion-postgres -- \
  pg_dump -U hyperion -Fc hyperion > "hyperion-$(date +%F).dump"

kubectl -n hyperion get secret hyperion-encryption -o yaml > hyperion-encryption.yaml
```

With an external Postgres, take the dump with the server's own tools and copy the Secret with
`kubectl`. The custom format (`-Fc`) is the one `pg_restore` reads:

```bash
pg_dump "$HYPERION_DATABASE_URL" -Fc > "hyperion-$(date +%F).dump"
kubectl -n hyperion get secret hyperion-encryption -o yaml > hyperion-encryption.yaml
```

Keep both files somewhere the cluster is not. `deploy/kind/smoke.sh` performs exactly these steps
and reads the data back after restoring.

## Restore

Restore the key **before** the API starts, then the database, then start the API. The API runs
migrations at startup; a dump taken from an older release is brought forward by them.

```bash
# 1. Stop the processes that hold connections.
kubectl -n hyperion scale deployment/hyperion-api deployment/hyperion-worker --replicas=0
kubectl -n hyperion wait --for=delete pod -l 'app.kubernetes.io/component in (api,worker)'

# 2. Restore the key Secret if it was lost (replace or reinstall first if the release is gone).
kubectl -n hyperion apply -f hyperion-encryption.yaml

# 3. Restore the database.
kubectl -n hyperion exec -i statefulset/hyperion-postgres -- \
  pg_restore -U hyperion -d hyperion --clean --if-exists < hyperion-YYYY-MM-DD.dump

# 4. Start the API and the worker again.
kubectl -n hyperion scale deployment/hyperion-api --replicas=2
kubectl -n hyperion scale deployment/hyperion-worker --replicas=1
```

For an external database, run `pg_restore --clean --if-exists -d "$HYPERION_DATABASE_URL"
hyperion-YYYY-MM-DD.dump` with no API pods connected, then scale the Deployments back up.

A reinstall with a fresh release needs the key as a values override, so the new Secret is created
with the old key:

```bash
helm upgrade --install hyperion deploy/helm/hyperion \
  --namespace hyperion \
  --set-string encryption.value="$(kubectl -n hyperion get secret hyperion-encryption -o jsonpath='{.data.encryption-key}' | base64 -d)"
```

## Upgrade

1. **Take a backup.** Always. Migrations are forward-only.
2. Change the image tag or values and run `helm upgrade --install`. The `pre-upgrade` migration Job
   applies the new schema before the new pods start.
3. Watch the rollout: `kubectl -n hyperion rollout status deployment/hyperion-api` and the same for
   the worker.

Rollback has two parts, and they do not undo each other automatically:

```bash
helm rollback hyperion 1 -n hyperion
```

That restores the old image and values. It does **not** undo a migration. If the new release added a
migration, the old binary still sees the new schema; if that is not safe, restore the backup taken
before the upgrade into a clean database, restore the matching key, then roll the release back.
There is no down migration.

## Encryption key rotation

**Not supported by this release.** The binary has no re-encrypt command, and changing
`HYPERION_ENCRYPTION_KEY` makes every stored project secret, embed key and webhook secret
unreadable. Keep the key stable and back it up with the database.

Rotating means starting a new instance with the new key and re-entering every secret by hand from a
secure copy; the old ciphertext cannot be recovered. Do that only during a maintenance window, and
restore the old key immediately if a secret is missing.

## Verifying the chart

```bash
helm lint deploy/helm/hyperion
helm template hyperion deploy/helm/hyperion >/dev/null
helm template hyperion deploy/helm/hyperion -f deploy/helm/hyperion/values-production.yaml >/dev/null
```

The end-to-end proof on kind, including the backup and restore in this file:

```bash
deploy/kind/smoke.sh
```

It creates a cluster, builds and loads the image, installs with the bundled Postgres, creates an org,
a project and a secret, backs up, uninstalls, deletes the data, reinstalls, restores, reads the data
back, upgrades with a changed value and reads it back again. It deletes the cluster on exit.
