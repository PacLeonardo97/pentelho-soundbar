#!/bin/sh
set -eu

# Resolve relative paths exactly as the backend: from the server workspace.
case "${DATA_PATH:-/app/apps/server/data}" in
    /*) data_path="${DATA_PATH:-/app/apps/server/data}" ;;
    *) data_path="/app/apps/server/${DATA_PATH}" ;;
esac
export DATA_PATH="$data_path"

# Never silently replace a legacy database with an empty one at the new path.
if [ "$data_path" != "/app/data" ] && \
   [ -f /app/data/database/soundbot.sqlite ] && \
   [ ! -f "$data_path/database/soundbot.sqlite" ]; then
    echo "[SoundBot] A legacy database exists at /app/data/database/soundbot.sqlite." >&2
    echo "[SoundBot] Stop the old container, back up its database directory, and restore it into the mounted data directory before starting." >&2
    exit 1
fi

echo "[SoundBot] Initializing persistent data at $data_path"
mkdir -p \
    "$data_path/database" \
    "$data_path/sounds" \
    "$data_path/identity" \
    "$data_path/videos" \
    "$data_path/video-thumbnails"

if [ "$(id -u)" = "0" ]; then
    find "$data_path" \
        \( ! -user node -o ! -group node \) \
        -exec chown -h node:node {} +
    exec gosu node "$@"
fi

exec "$@"
