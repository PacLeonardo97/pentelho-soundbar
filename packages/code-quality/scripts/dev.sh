#!/usr/bin/env bash

set -o pipefail

# ============================================================
# Terminal colors
# ============================================================

RED=$'\033[1;31m'
GREEN=$'\033[1;32m'
YELLOW=$'\033[1;33m'
BLUE=$'\033[1;34m'
GRAY=$'\033[90m'
BOLD=$'\033[1m'
RESET=$'\033[0m'

# ============================================================
# Environment detection
# ============================================================

cd "$(dirname "${BASH_SOURCE[0]}")/.." || exit 1

detect_os() {
    case "$(uname -s 2>/dev/null)" in
        Darwin)
            printf 'macOS'
            ;;
        MINGW*|MSYS*|CYGWIN*|Windows_NT)
            printf 'Windows'
            ;;
        Linux)
            if grep -qi microsoft /proc/version 2>/dev/null; then
                printf 'Windows / WSL'
            else
                printf 'Linux'
            fi
            ;;
        *)
            printf 'Unknown'
            ;;
    esac
}

OS="$(detect_os)"

HEALTH_CHECK_INTERVAL=15
SHUTTING_DOWN=0
WATCHER_PID=""
ACTIVE_PID=""
SLEEP_PID=""

# ============================================================
# Terminal presentation
# ============================================================

separator() {
    printf '%s%s%s\n' \
        "$GRAY" \
        "──────────────────────────────────────────────────" \
        "$RESET"
}

header() {
    printf '\n%sLOCAL · CODE QUALITY%s\n' "$BLUE" "$RESET"
    separator
    printf '%sEnvironment: %s%s\n\n' "$GRAY" "$OS" "$RESET"
}

info() {
    printf '%s●%s %s\n' "$BLUE" "$RESET" "$*"
}

success() {
    printf '%s✓ %s%s\n' "$GREEN" "$*" "$RESET"
}

error() {
    printf '\n%s✗ %s%s\n' "$RED" "$*" "$RESET"
}

warning() {
    printf '%s! %s%s\n' "$YELLOW" "$*" "$RESET"
}

resolution() {
    printf '\n%sHow to resolve · %s%s\n\n' \
        "$YELLOW" "$OS" "$RESET"
}

instruction() {
    printf '  %s\n' "$*"
}

command_hint() {
    printf '     %s%s%s\n' "$GRAY" "$*" "$RESET"
}

# ============================================================
# Persistent Turbo development task
# ============================================================

run_managed() {
    local status=0

    "$@" < /dev/null &
    ACTIVE_PID=$!

    wait "$ACTIVE_PID" || status=$?

    ACTIVE_PID=""

    return "$status"
}

stop_active_operation() {
    if [ -z "$ACTIVE_PID" ]; then
        return 0
    fi

    if kill -0 "$ACTIVE_PID" 2>/dev/null; then
        info "Stopping active operation..."

        kill -TERM "$ACTIVE_PID" 2>/dev/null || true
    fi

    wait "$ACTIVE_PID" 2>/dev/null || true

    ACTIVE_PID=""
}

managed_sleep() {
    sleep "$1" &
    SLEEP_PID=$!

    wait "$SLEEP_PID" 2>/dev/null || true

    SLEEP_PID=""
}

stop_managed_sleep() {
    if [ -z "$SLEEP_PID" ]; then
        return 0
    fi

    kill -TERM "$SLEEP_PID" 2>/dev/null || true
    wait "$SLEEP_PID" 2>/dev/null || true

    SLEEP_PID=""
}

start_watcher() {
    if [ -n "$WATCHER_PID" ] &&
        kill -0 "$WATCHER_PID" 2>/dev/null; then
        return 0
    fi

    printf '\n'
    info "Starting automatic source monitoring..."

    bash ../../scripts/toolchain.sh exec quality \
        node scripts/analysis/watcher.mjs &

    WATCHER_PID=$!
}

stop_watcher() {
    if [ -z "$WATCHER_PID" ]; then
        return 0
    fi

    if kill -0 "$WATCHER_PID" 2>/dev/null; then
        info "Stopping automatic source monitoring..."

        kill -TERM "$WATCHER_PID" 2>/dev/null || true
    fi

    wait "$WATCHER_PID" 2>/dev/null || true

    WATCHER_PID=""
}

shutdown() {
    local shutdown_status="${1:-0}"
    if [ "$SHUTTING_DOWN" -eq 1 ]; then
        return
    fi

    SHUTTING_DOWN=1

    trap '' INT TERM HUP

    stop_managed_sleep
    stop_active_operation

    stop_watcher

    printf '\n'
    separator

    info "Stopping code quality services..."


    success "Code quality session finished."

    exit "$shutdown_status"
}

wait_for_shutdown() {
    while true; do
        managed_sleep 5
    done
}

trap 'shutdown 130' INT
trap 'shutdown 143' TERM
trap 'shutdown 129' HUP


standby() {
    printf '\n'

    success "Frontend and backend are unaffected."

    separator

    printf '%sStatus: Waiting for the next development session.%s\n' \
        "$GRAY" "$RESET"

    wait_for_shutdown
}

# ============================================================
# Watcher monitoring
# ============================================================

monitor_services() {
    printf '\n'

    info "Monitoring local code quality watcher."
    info "Health check interval: ${HEALTH_CHECK_INTERVAL}s"

    while true; do
        managed_sleep "$HEALTH_CHECK_INTERVAL"

        if [ -z "$WATCHER_PID" ] ||
            ! kill -0 "$WATCHER_PID" 2>/dev/null; then

            warning "File watcher stopped unexpectedly."

            stop_watcher
            start_watcher
        fi
    done
}

# ============================================================
# Code quality initialization
# ============================================================

header

printf '\n'

info "Validating code quality toolchains..."

if ! run_managed bash ../../scripts/toolchain.sh exec node npm run --silent check:tools; then
    error "Required code quality tools are unavailable."

    resolution

    instruction "Review the toolchain validation output above."
    instruction "Install the missing tools and restart development."

    standby
fi

success "Code quality toolchains validated."

printf '\n'

# ============================================================
# Initial analysis
# ============================================================

printf '\n'
separator

info "Starting initial code quality analysis..."

if ! run_managed bash ../../scripts/toolchain.sh exec quality \
    node scripts/analysis/analyze.mjs; then

    error "Code quality analysis completed with errors."

    warning "Review the reports in packages/code-quality/.cache/logs."

else
    success "Code quality analysis completed successfully."
fi

printf '\n'
separator

success "Local code quality monitoring is available."

printf '%sStatus: Ready%s\n' "$GRAY" "$RESET"

start_watcher
monitor_services
