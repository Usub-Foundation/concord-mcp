#!/usr/bin/env sh
# Disposable services for `cargo test` (removed when stopped):
#   Postgres 127.0.0.1:55440, Redis 127.0.0.1:56379, Vault (dev mode) 127.0.0.1:58200.
#   scripts/test-db.sh          start
#   scripts/test-db.sh stop     stop and remove
# Tests that need Redis or Vault are skipped when their variables are not set.
set -eu
PG=concord-test-pg
REDIS=concord-test-redis
VAULT=concord-test-vault
if [ "${1:-}" = "stop" ]; then
  for n in "$PG" "$REDIS" "$VAULT"; do
    docker stop "$n" >/dev/null 2>&1 && echo "stopped $n" || true
  done
  exit 0
fi
running() { docker ps --format '{{.Names}}' | grep -qx "$1"; }
if running "$PG"; then
  echo "$PG is already running"
else
  docker run -d --rm --name "$PG" --memory=1g \
    -e POSTGRES_USER=concord -e POSTGRES_PASSWORD=concord -e POSTGRES_DB=concord \
    -p 127.0.0.1:55440:5432 postgres:17-alpine \
    -c max_connections=300 -c fsync=off -c synchronous_commit=off -c full_page_writes=off >/dev/null
  until docker exec "$PG" pg_isready -U concord >/dev/null 2>&1; do sleep 0.5; done
  echo "started $PG"
fi
if running "$REDIS"; then
  echo "$REDIS is already running"
else
  docker run -d --rm --name "$REDIS" --memory=256m -p 127.0.0.1:56379:6379 redis:7-alpine >/dev/null
  echo "started $REDIS"
fi
if running "$VAULT"; then
  echo "$VAULT is already running"
else
  docker run -d --rm --name "$VAULT" --memory=1g --cap-add=IPC_LOCK \
    -e VAULT_DEV_ROOT_TOKEN_ID=concord-test-root -p 127.0.0.1:58200:8200 hashicorp/vault:1.21.4 >/dev/null
  i=0
  until curl -fs -o /dev/null http://127.0.0.1:58200/v1/sys/health; do
    i=$((i + 1))
    [ "$i" -lt 120 ] || { echo "$VAULT did not start" >&2; exit 1; }
    sleep 0.5
  done
  echo "started $VAULT"
fi
echo "export DATABASE_URL=postgres://concord:concord@127.0.0.1:55440/concord"
echo "export CONCORD_TEST_REDIS_URL=redis://127.0.0.1:56379/0"
echo "export CONCORD_TEST_VAULT_ADDR=http://127.0.0.1:58200 CONCORD_TEST_VAULT_TOKEN=concord-test-root"
