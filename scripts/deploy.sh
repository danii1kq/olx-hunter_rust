#!/usr/bin/env bash
# Replace the app in an existing Compose deployment. Usage:
#   scripts/deploy.sh user@host [remote_dir] [git_ref]
set -euo pipefail

host="${1:?usage: deploy.sh user@host [remote_dir] [git_ref]}"
project="${2:-olx-hunter_rust}"
project="${project#\~/}"
ref="${3:-HEAD}"
if [[ "$project" == *[!a-zA-Z0-9/._-]* || "$project" == -* ]]; then
  echo 'Use a server directory path without spaces.' >&2
  exit 2
fi
sha=$(git rev-parse --verify --end-of-options "$ref^{commit}")
archive=$(mktemp)
trap 'rm -f -- "$archive"' EXIT
git archive --format=tar "$sha" -o "$archive"

stage=$(ssh -o BatchMode=yes -- "$host" 'mktemp -d /tmp/olx-hunter.XXXXXXXX')
[[ "$stage" =~ ^/tmp/olx-hunter\.[a-zA-Z0-9]+$ ]]
scp -q -B -- "$archive" "$host:$stage/source.tar"

ssh -o BatchMode=yes -- "$host" bash -s -- "$project" "$stage" "$sha" <<'REMOTE'
set -euo pipefail

project=$1
stage=$2
sha=$3
trap 'rm -f -- "$stage/source.tar"; find "$stage" -depth -mindepth 1 -delete; rmdir -- "$stage"' EXIT
if [[ "$project" != /* ]]; then project="$HOME/$project"; fi
cd "$project"
exec 9>.deploy.lock
flock -n 9

container=$(docker compose ps -q app)
test -n "$container"
previous=$(docker inspect --format '{{.Image}}' "$container")
active=$(docker inspect --format '{{.Config.Image}}' "$container")
candidate="olx-hunter:$sha"
backup="data/backups/pre-${sha:0:12}-${stage##*.}.sqlite3"

mkdir -- "$stage/source"
tar -xf "$stage/source.tar" -C "$stage/source"
docker build --label "org.opencontainers.image.revision=$sha" -t "$candidate" "$stage/source"
docker compose exec -T app ./olx-hunter backup --output "$backup"
docker compose exec -T app test -s "$backup"
rollback="olx-hunter:rollback-${stage##*.}"
docker image tag "$previous" "$rollback"

up() { docker compose up -d --no-deps --no-build --wait --wait-timeout 100 app; }

check() {
  docker compose exec -T app sh -es <<'CHECK'
set -e
local_url=http://127.0.0.1:8765
health=$(curl -fsS --max-time 12 "$local_url/healthz")
html=$(curl -fsS --max-time 12 "$local_url/")
assets=$(printf '%s\n' "$html" | grep -Eo '/assets/[a-zA-Z0-9_.-]+')
test -n "$assets"
for asset in $assets; do curl -fsS --max-time 12 -o /dev/null "$local_url$asset"; done
if [ "${OLX_HUNTER_MODE:-local}" = telegram ]; then
  public_url=${PUBLIC_BASE_URL%/}
  test -n "$public_url"
  test "$(curl -fsS --max-time 15 "$public_url/healthz")" = "$health"
  test "$(curl -fsS --max-time 15 "$public_url/")" = "$html"
  for asset in $assets; do curl -fsS --max-time 15 -o /dev/null "$public_url$asset"; done
fi
printf '%s\n' "$health"
CHECK
}

revision() {
  docker inspect --format '{{index .Config.Labels "org.opencontainers.image.revision"}}' "$(docker compose ps -q app)"
}

restore_database() {
  docker compose stop app >/dev/null 2>&1 || true
  docker compose run --rm --no-deps --entrypoint sh app -c \
    "set -e; test -s '/app/$backup'; cp '/app/$backup' /app/data/hunter.sqlite3; rm -f /app/data/hunter.sqlite3-wal /app/data/hunter.sqlite3-shm"
}

docker image tag "$candidate" "$active"
if up && [[ "$(revision)" == "$sha" ]] && check; then
  printf 'Deployed %s\nSQLite backup: %s\nRollback image: %s\n' "$sha" "$backup" "$rollback"
else
  echo 'Release verification failed. Restoring the previous image and pre-release database.' >&2
  if ! restore_database; then
    echo 'CRITICAL: database restore failed; manual recovery required.' >&2
    exit 2
  fi
  docker image tag "$rollback" "$active"
  up && check
  exit 1
fi
REMOTE
