#!/usr/bin/env bash
# The M9 proof: install Hyperion on kind, create an org, a project and a stored secret, take the
# documented backup, remove the release and its data, reinstall, restore the database and the
# encryption key, and read all three back. Then upgrade the release with a changed value and check
# again.
#
# Requirements: docker, kind, helm 3.8+, kubectl, curl and python3 on PATH.
#
# Run from anywhere:  deploy/kind/smoke.sh
# Keep the cluster for debugging:  KEEP_CLUSTER=1 deploy/kind/smoke.sh
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
CLUSTER="${CLUSTER:-hyperion-smoke}"
NAMESPACE="${NAMESPACE:-hyperion}"
RELEASE="${RELEASE:-hyperion}"
IMAGE_REPOSITORY="${IMAGE_REPOSITORY:-hyperion-smoke}"
IMAGE_TAG="${IMAGE_TAG:-smoke}"
IMAGE="${IMAGE_REPOSITORY}:${IMAGE_TAG}"
POSTGRES_IMAGE="${POSTGRES_IMAGE:-postgres:17-alpine}"
LOCAL_PORT="${LOCAL_PORT:-18080}"
CHART="${ROOT}/deploy/helm/hyperion"
WORK="$(mktemp -d "${TMPDIR:-/tmp}/hyperion-smoke.XXXXXX")"
COOKIES="${WORK}/cookies.txt"
PORT_FORWARD_PID=""

log() { printf 'smoke: %s\n' "$*" >&2; }
die() { log "FAILED: $*"; exit 1; }

need() { command -v "$1" >/dev/null 2>&1 || die "$1 is not installed"; }
need docker
need kind
need helm
need kubectl
need curl
need python3

json() { python3 -c 'import json,sys; print(json.load(sys.stdin)'"$1"')'; }

cleanup() {
  local status=$?
  trap - EXIT
  if [ -n "$PORT_FORWARD_PID" ]; then
    kill "$PORT_FORWARD_PID" 2>/dev/null || true
    wait "$PORT_FORWARD_PID" 2>/dev/null || true
  fi
  if [ "$status" -ne 0 ]; then
    log "collecting diagnostics"
    kubectl get pods -n "$NAMESPACE" -o wide 2>/dev/null || true
    kubectl get events -n "$NAMESPACE" --sort-by=.lastTimestamp 2>/dev/null | tail -20 || true
    kubectl logs -n "$NAMESPACE" -l app.kubernetes.io/component=api --tail=80 2>/dev/null || true
    kubectl logs -n "$NAMESPACE" -l app.kubernetes.io/component=worker --tail=80 2>/dev/null || true
  fi
  if [ "${KEEP_CLUSTER:-0}" = "1" ]; then
    log "keeping cluster $CLUSTER and work directory $WORK"
  else
    kind delete cluster --name "$CLUSTER" >/dev/null 2>&1 || true
    rm -rf "$WORK"
  fi
  exit "$status"
}
trap cleanup EXIT

start_port_forward() {
  if [ -n "$PORT_FORWARD_PID" ]; then
    kill "$PORT_FORWARD_PID" 2>/dev/null || true
    wait "$PORT_FORWARD_PID" 2>/dev/null || true
    PORT_FORWARD_PID=""
  fi
  kubectl -n "$NAMESPACE" port-forward "svc/${RELEASE}" "${LOCAL_PORT}:80" \
    >"${WORK}/port-forward.log" 2>&1 &
  PORT_FORWARD_PID=$!
  local ready=0
  for _ in $(seq 1 60); do
    if curl -fsS "http://127.0.0.1:${LOCAL_PORT}/readyz" >/dev/null 2>&1; then
      ready=1
      break
    fi
    sleep 1
  done
  [ "$ready" = "1" ] || die "the API did not become ready on 127.0.0.1:${LOCAL_PORT}"
}

api() { # method path [body]
  local method=$1 path=$2 body=${3:-}
  if [ -n "$body" ]; then
    curl -fsS -X "$method" -b "$COOKIES" -c "$COOKIES" \
      -H 'content-type: application/json' -H 'x-requested-with: hyperion' \
      -d "$body" "http://127.0.0.1:${LOCAL_PORT}${path}"
  else
    curl -fsS -X "$method" -b "$COOKIES" -c "$COOKIES" \
      -H 'x-requested-with: hyperion' "http://127.0.0.1:${LOCAL_PORT}${path}"
  fi
}

install_release() { # encryption key (empty means let the chart make one)
  local key=${1:-}
  local args=(
    upgrade --install "$RELEASE" "$CHART"
    --namespace "$NAMESPACE" --create-namespace
    --set "image.repository=${IMAGE_REPOSITORY}"
    --set "image.tag=${IMAGE_TAG}"
    --set "image.pullPolicy=Never"
    --set "database.url="
    --set "database.bundled.enabled=true"
    --set "database.bundled.image=${POSTGRES_IMAGE}"
    --set "config.publicUrl=http://127.0.0.1:${LOCAL_PORT}"
    --set "config.cookieSecure=false"
    --set "replicaCount=1"
    --set "workerReplicaCount=1"
    --set "pdb.api.enabled=false"
    --set "pdb.worker.enabled=false"
    --wait --timeout 10m
  )
  if [ -n "$key" ]; then
    args+=(--set-string "encryption.value=${key}")
  fi
  helm "${args[@]}"
}

wait_for_rollout() {
  kubectl -n "$NAMESPACE" rollout status "statefulset/${RELEASE}-postgres" --timeout=300s >/dev/null
  kubectl -n "$NAMESPACE" rollout status "deployment/${RELEASE}-api" --timeout=300s >/dev/null
  kubectl -n "$NAMESPACE" rollout status "deployment/${RELEASE}-worker" --timeout=300s >/dev/null
}

login() {
  api POST /v1/auth/login \
    "{\"email\":\"smoke@example.com\",\"password\":\"correct horse battery staple\"}" >/dev/null
}

check_data() {
  local org_id=$1 project_id=$2
  api GET /v1/me >"${WORK}/me.json"
  [ "$(json '["orgs"][0]["org"]["id"]' <"${WORK}/me.json")" = "$org_id" ] \
    || die "the restored account is not in org $org_id"
  api GET "/v1/projects/${project_id}" >"${WORK}/project.json"
  [ "$(json '["id"]' <"${WORK}/project.json")" = "$project_id" ] \
    || die "project $project_id did not come back"
  api GET "/v1/projects/${project_id}/secrets" >"${WORK}/secrets.json"
  python3 - "$WORK/secrets.json" <<'PY'
import json, sys
body = json.load(open(sys.argv[1], encoding="utf-8"))
names = [row["name"] for row in body["data"]]
assert "SMOKE_SECRET" in names, names
PY
}

log "creating kind cluster ${CLUSTER}"
kind create cluster --name "$CLUSTER" --wait 120s >/dev/null

log "building ${IMAGE}"
docker build -t "$IMAGE" "$ROOT" >/dev/null
kind load docker-image "$IMAGE" --name "$CLUSTER" >/dev/null


log "installing ${RELEASE} with the bundled evaluation database"
install_release
wait_for_rollout

start_port_forward
log "creating the org, the project and a stored secret"
signup=$(curl -fsS -c "$COOKIES" -H 'content-type: application/json' \
  -d '{"email":"smoke@example.com","name":"Smoke","password":"correct horse battery staple","orgName":"Smoke Org"}' \
  "http://127.0.0.1:${LOCAL_PORT}/v1/auth/signup")
ORG_ID=$(printf '%s' "$signup" | json '["org"]["id"]')
PROJECT=$(api POST "/v1/orgs/${ORG_ID}/projects" '{"name":"Smoke Project"}')
PROJECT_ID=$(printf '%s' "$PROJECT" | json '["id"]')
api PUT "/v1/projects/${PROJECT_ID}/secrets/SMOKE_SECRET" '{"value":"smoke-secret-value"}' >/dev/null

log "taking the documented backup"
POSTGRES_POD=$(kubectl -n "$NAMESPACE" get pod -l "app.kubernetes.io/component=postgres" \
  -o jsonpath='{.items[0].metadata.name}')
kubectl -n "$NAMESPACE" exec "$POSTGRES_POD" -- pg_dump -U hyperion -Fc hyperion >"${WORK}/hyperion.dump"
kubectl -n "$NAMESPACE" get secret "${RELEASE}-encryption" -o yaml >"${WORK}/encryption-secret.yaml"
kubectl -n "$NAMESPACE" get secret "${RELEASE}-encryption" \
  -o jsonpath='{.data.encryption-key}' | base64 -d >"${WORK}/encryption-key.txt"
[ -s "${WORK}/hyperion.dump" ] || die "pg_dump produced an empty file"
[ -s "${WORK}/encryption-key.txt" ] || die "the encryption key Secret is empty"

log "uninstalling the release and deleting its data"
if [ -n "$PORT_FORWARD_PID" ]; then
  kill "$PORT_FORWARD_PID" 2>/dev/null || true
  wait "$PORT_FORWARD_PID" 2>/dev/null || true
  PORT_FORWARD_PID=""
fi
helm uninstall "$RELEASE" --namespace "$NAMESPACE" --wait
kubectl delete namespace "$NAMESPACE" --wait=true --timeout=300s >/dev/null

log "reinstalling with the saved encryption key"
install_release "$(cat "${WORK}/encryption-key.txt")"
wait_for_rollout

log "restoring the database exactly as docs/deploy.md says"
kubectl -n "$NAMESPACE" scale "deployment/${RELEASE}-api" "deployment/${RELEASE}-worker" --replicas=0 >/dev/null
# "no matching resources" is the success case here: the pods may already be gone.
kubectl -n "$NAMESPACE" wait --for=delete pod -l "app.kubernetes.io/component in (api,worker)" --timeout=120s >/dev/null 2>&1 || true
sleep 2
POSTGRES_POD=$(kubectl -n "$NAMESPACE" get pod -l "app.kubernetes.io/component=postgres" \
  -o jsonpath='{.items[0].metadata.name}')
kubectl -n "$NAMESPACE" exec -i "$POSTGRES_POD" -- pg_restore -U hyperion -d hyperion \
  --clean --if-exists <"${WORK}/hyperion.dump"
kubectl -n "$NAMESPACE" scale "deployment/${RELEASE}-api" --replicas=1 >/dev/null
kubectl -n "$NAMESPACE" scale "deployment/${RELEASE}-worker" --replicas=1 >/dev/null
kubectl -n "$NAMESPACE" rollout status "deployment/${RELEASE}-api" --timeout=300s >/dev/null
kubectl -n "$NAMESPACE" rollout status "deployment/${RELEASE}-worker" --timeout=300s >/dev/null

start_port_forward
log "checking the org, the project and the stored secret came back"
login
check_data "$ORG_ID" "$PROJECT_ID"

log "upgrading with a changed value"
helm upgrade "$RELEASE" "$CHART" --namespace "$NAMESPACE" --reuse-values \
  --set "config.rustLog=debug" --wait --timeout 10m >/dev/null
kubectl -n "$NAMESPACE" rollout status "deployment/${RELEASE}-api" --timeout=300s >/dev/null
start_port_forward
login
check_data "$ORG_ID" "$PROJECT_ID"

log "ok: install, backup, restore and upgrade verified"
