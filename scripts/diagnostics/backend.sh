#!/usr/bin/env bash
# Read-only, non-destructive diagnostic collector for Pentelho Soundbar backend
# on Docker / Raspberry Pi 5 (Linux ARM64).
#
# Usage:
#   ./scripts/diagnostics/backend.sh
#   ./scripts/diagnostics/backend.sh -o /tmp/soundbot-diag.txt
#   ./scripts/diagnostics/backend.sh -c teamspeak-soundbot-server -l 300 -o diag.txt
#
# Security: NEVER exports secrets, tokens, passwords, or raw .env files.
# Safety:   NEVER restarts containers, deletes files, or mutates host/container state.

set -uo pipefail

CONTAINER_FILTER="teamspeak-soundbot-server"
LOG_LINES=200
OUTPUT_FILE=""

while getopts ":c:l:o:h" opt; do
  case "$opt" in
    c) CONTAINER_FILTER="$OPTARG" ;;
    l) LOG_LINES="$OPTARG" ;;
    o) OUTPUT_FILE="$OPTARG" ;;
    h)
      sed -n '2,12p' "$0"
      exit 0
      ;;
    \?)
      echo "Unknown option: -$OPTARG" >&2
      exit 1
      ;;
  esac
done

section() {
  printf '\n============================================================\n'
  printf ' %s\n' "$1"
  printf '============================================================\n'
}

collect_report() {
  echo "Pentelho Soundbar — Backend Diagnostic Report"
  echo "Generated (UTC): $(date -u '+%Y-%m-%dT%H:%M:%SZ')"
  echo "Hostname: $(hostname 2>/dev/null || echo unknown)"

  section "HOST SYSTEM & KERNEL"
  uname -a 2>/dev/null || true
  if [ -r /etc/os-release ]; then
    grep -E '^(PRETTY_NAME|VERSION_ID)=' /etc/os-release || true
  fi

  section "CPU ARCHITECTURE & CAPABILITIES"
  if command -v lscpu >/dev/null 2>&1; then
    lscpu 2>/dev/null | grep -E 'Architecture|Model name|CPU\(s\)|Flags|Features' || true
  fi
  if [ -r /proc/cpuinfo ]; then
    grep -m 1 -E '^(model name|Hardware|Model|Features|Flags)' /proc/cpuinfo || true
    grep -m 1 -E '^Features' /proc/cpuinfo || true
  fi

  section "HOST MEMORY"
  free -h 2>/dev/null || true

  section "KERNEL CRASH / OOM / SIGILL EVENTS (dmesg)"
  if command -v dmesg >/dev/null 2>&1; then
    dmesg -T 2>/dev/null | grep -iE 'oom|killed process|sigill|sigsegv|sigabrt|illegal instruction|soundbot-server' | tail -n 50 || echo "(no matching dmesg entries or insufficient privileges)"
  else
    echo "dmesg unavailable"
  fi

  section "DOCKER CONTAINER DISCOVERY"
  if ! command -v docker >/dev/null 2>&1; then
    echo "docker CLI not found"
    return 0
  fi

  CONTAINER_ID="$(docker ps -aq --filter "label=com.docker.compose.service=${CONTAINER_FILTER}" | head -n 1)"
  if [ -z "$CONTAINER_ID" ]; then
    CONTAINER_ID="$(docker ps -aq --filter "name=${CONTAINER_FILTER}" | head -n 1)"
  fi

  if [ -z "$CONTAINER_ID" ]; then
    echo "No container found matching '${CONTAINER_FILTER}'."
    docker ps -a --format 'table {{.ID}}\t{{.Names}}\t{{.Status}}\t{{.Image}}' 2>/dev/null || true
    return 0
  fi

  echo "Container ID: $CONTAINER_ID"

  section "CONTAINER STATE, RESTARTS, EXIT CODE & OOM"
  docker inspect --format 'Name:          {{.Name}}
Image:         {{.Config.Image}}
ImageID:       {{.Image}}
Status:        {{.State.Status}}
Running:       {{.State.Running}}
Paused:        {{.State.Paused}}
Restarting:    {{.State.Restarting}}
OOMKilled:     {{.State.OOMKilled}}
Dead:          {{.State.Dead}}
Pid:           {{.State.Pid}}
ExitCode:      {{.State.ExitCode}}
Error:         {{.State.Error}}
StartedAt:     {{.State.StartedAt}}
FinishedAt:    {{.State.FinishedAt}}
RestartCount:  {{.RestartCount}}
Health:        {{if .State.Health}}{{.State.Health.Status}}{{else}}none{{end}}' "$CONTAINER_ID" 2>/dev/null || true

  section "CONTAINER RESOURCE LIMITS & LIVE STATS"
  docker inspect --format 'MemoryLimit:   {{.HostConfig.Memory}}
MemorySwap:    {{.HostConfig.MemorySwap}}
NanoCpus:      {{.HostConfig.NanoCpus}}
CpuQuota:      {{.HostConfig.CpuQuota}}
CpuPeriod:     {{.HostConfig.CpuPeriod}}' "$CONTAINER_ID" 2>/dev/null || true
  docker stats --no-stream --format 'table {{.Name}}\t{{.CPUPerc}}\t{{.MemUsage}}\t{{.MemPerc}}\t{{.PIDs}}' "$CONTAINER_ID" 2>/dev/null || true

  section "BUILD METADATA (SAFE NON-SECRET ENV KEYS)"
  docker inspect --format '{{range .Config.Env}}{{println .}}{{end}}' "$CONTAINER_ID" 2>/dev/null \
    | grep -E '^(NODE_ENV|BUILD_GIT_SHA|LOG_LEVEL|SERVER_PORT|DATA_PATH|DATA_DIR|VOSK_WORKER_BIN|VOSK_MODEL_PATH|VOSK_MODEL_NAME|PIPER_BIN|PIPER_MODELS_DIR|ESPEAK_BIN|WHISPER_WORKER_BIN|WHISPER_MODELS_DIR|WHISPER_THREADS)=' || true

  section "HEALTHCHECK LOGS (LAST 5)"
  docker inspect --format '{{if .State.Health}}{{range .State.Health.Log}}[{{.Start}}] exit={{.ExitCode}} {{.Output}}{{end}}{{end}}' "$CONTAINER_ID" 2>/dev/null | tail -n 15 || true

  section "RECENT DOCKER EVENTS (LAST 24H)"
  docker events --since 24h --until 0s --filter "container=${CONTAINER_ID}" --format '{{.Time}} {{.Action}} {{.Actor.Attributes}}' 2>/dev/null | tail -n 40 || true

  section "RUNTIME DEPENDENCIES & WHISPER MODELS INSIDE CONTAINER"
  docker exec "$CONTAINER_ID" sh -c '
    echo "--- Binary & Linked Libraries ---"
    ls -lh /usr/local/bin/soundbot-server 2>/dev/null || true
    ldd /usr/local/bin/soundbot-server 2>/dev/null || true
    echo "--- Runtime Tools ---"
    ffmpeg -version 2>/dev/null | head -n 1 || true
    espeak-ng --version 2>/dev/null | head -n 1 || true
    /opt/voice-native/bin/soundbot-vosk-worker --version 2>/dev/null || true
    /opt/voice-native/bin/piper_exe --help >/dev/null 2>&1 && echo "piper: native runtime available" || echo "piper: unavailable"
    echo "--- Whisper Models (/app/data/models/whisper) ---"
    if [ -d /app/data/models/whisper ]; then
      ls -lh /app/data/models/whisper/
      for f in /app/data/models/whisper/*.bin; do
        [ -f "$f" ] || continue
        magic="$(head -c 4 "$f" | od -An -tx1 | tr -d " \n")"
        sha="$(sha256sum "$f" 2>/dev/null | awk "{print \$1}")"
        echo "  $(basename "$f"): magic=0x${magic} sha256=${sha}"
      done
    else
      echo "(no /app/data/models/whisper directory)"
    fi
  ' 2>/dev/null || echo "(container not running or docker exec unavailable)"

  section "RECENT BACKEND LOGS (LAST ${LOG_LINES} LINES)"
  docker logs --timestamps --tail "$LOG_LINES" "$CONTAINER_ID" 2>&1 || true
}

if [ -n "$OUTPUT_FILE" ]; then
  collect_report > "$OUTPUT_FILE"
  echo "Diagnostic report written to: $OUTPUT_FILE"
else
  collect_report
fi
