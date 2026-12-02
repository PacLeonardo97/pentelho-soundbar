#!/usr/bin/env bash
set -euo pipefail

cd -- "$(dirname -- "${BASH_SOURCE[0]}")"

if [[ "$(git branch --show-current)" != "main" ]]; then
    echo "Deployment requires the main branch." >&2
    exit 1
fi

echo "Updating repository..."
git pull --ff-only origin main

echo "Building Docker images..."
docker compose build --pull

echo "Starting services and waiting for health checks..."
docker compose up -d --remove-orphans --wait

docker compose ps

echo "Deployment completed successfully."