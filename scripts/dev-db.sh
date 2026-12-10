#!/usr/bin/env bash
# Starts the compose Postgres if it is not already answering, and prints the URL tests use.
# Tests create and drop their own databases on this server, so they never touch "hyperion".
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"
port="${HYPERION_PG_PORT:-54329}"
url="postgres://hyperion:hyperion@localhost:${port}/postgres"
if ! (exec 3<>"/dev/tcp/127.0.0.1/${port}") 2>/dev/null; then
  docker compose up -d postgres >&2
fi
for _ in $(seq 1 60); do
  if docker compose exec -T postgres pg_isready -U hyperion >/dev/null 2>&1 || (exec 3<>"/dev/tcp/127.0.0.1/${port}") 2>/dev/null; then
    echo "$url"; exit 0
  fi
  sleep 1
done
echo "dev-db: Postgres did not start on port ${port}" >&2
exit 1
