#!/usr/bin/env bash
# Deploy to a VDS over SSH. Usage:
#   scripts/deploy.sh user@host [remote_dir] [tunnel]
# The server must already have .env with secrets and config.local.toml
# (or complete the first-run wizard in the app). Docker Compose v2 required.
set -euo pipefail

HOST="${1:?usage: deploy.sh user@host [remote_dir] [tunnel]}"
REMOTE_DIR="${2:-~/olx-hunter_rust}"
PROFILE=""
if [ "${3:-}" = "tunnel" ]; then
  PROFILE="--profile tunnel"
fi

ssh "$HOST" "mkdir -p '$REMOTE_DIR'"
rsync -az \
  --exclude '.git' --exclude 'target' --exclude 'node_modules' \
  --exclude 'frontend/node_modules' --exclude 'frontend/dist' \
  --exclude 'data' --exclude '.env' --exclude 'config.local.toml' \
  --exclude '.agents' --exclude 'skills-lock.json' \
  ./ "$HOST:$REMOTE_DIR/"

ssh "$HOST" "cd '$REMOTE_DIR' && docker compose $PROFILE up -d --build && curl -fsS http://127.0.0.1:8765/healthz && echo"
echo "Deployed to $HOST:$REMOTE_DIR"
