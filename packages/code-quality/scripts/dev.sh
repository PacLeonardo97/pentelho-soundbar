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

DOCKER_RETRY_INTERVAL=10
HEALTH_CHECK_INTERVAL=15
SONAR_STARTED=0
SHUTTING_DOWN=0
WATCHER_PID=""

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
    printf '\n%sSONARQUBE · CODE QUALITY%s\n' "$BLUE" "$RESET"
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

start_watcher() {
    if [ -n "$WATCHER_PID" ] &&
        kill -0 "$WATCHER_PID" 2>/dev/null; then
        return 0
    fi

    printf '\n'
    info "Starting automatic source monitoring..."

    bash ../../scripts/toolchain.sh exec quality \
        node scripts/watcher.mjs &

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
    if [ "$SHUTTING_DOWN" -eq 1 ]; then
        return
    fi

    SHUTTING_DOWN=1

    trap '' INT TERM

    stop_watcher

    printf '\n'
    separator

    info "Stopping code quality services..."

    if [ "$SONAR_STARTED" -eq 1 ]; then
        if docker info >/dev/null 2>&1; then
            if npm run --silent stop; then
                success "SonarQube and PostgreSQL stopped."
                success "Persistent data and analysis history preserved."
            else
                warning "Unable to stop the code quality containers."
            fi
        else
            warning "Docker is unavailable. Container cleanup skipped."
        fi
    fi

    success "Code quality session finished."

    exit 0
}

wait_for_shutdown() {
    while true; do
        sleep 5 &
        wait "$!"
    done
}

trap shutdown INT TERM


standby() {
    printf '\n'

    success "Frontend and backend are unaffected."

    separator

    printf '%sStatus: Waiting for the next development session.%s\n' \
        "$GRAY" "$RESET"

    wait_for_shutdown
}

# ============================================================
# Docker installation instructions
# ============================================================

docker_install_instructions() {
    resolution

    case "$OS" in
        macOS)
            instruction "1. Install Docker Desktop."
            command_hint "brew install --cask docker"
            instruction "2. Start Docker Desktop."
            command_hint "open -a Docker"
            ;;

        Windows)
            instruction "1. Install Docker Desktop using PowerShell."
            command_hint "winget install -e --id Docker.DockerDesktop"
            instruction "2. Start Docker Desktop with Linux containers."
            ;;

        "Windows / WSL")
            instruction "1. Install Docker Desktop on Windows."
            command_hint "winget install -e --id Docker.DockerDesktop"
            instruction "2. Enable WSL integration in Docker Desktop."
            ;;

        Linux)
            instruction "1. Install Docker Engine and Docker Compose."
            command_hint "https://docs.docker.com/engine/install/"
            instruction "2. Start the Docker service."
            command_hint "sudo systemctl start docker"
            ;;

        *)
            instruction "1. Install Docker for your operating system."
            command_hint "https://docs.docker.com/get-docker/"
            instruction "2. Start the Docker runtime."
            ;;
    esac

    instruction "3. SonarQube will start automatically."
}

# ============================================================
# Docker startup instructions
# ============================================================

docker_start_instructions() {
    resolution

    case "$OS" in
        macOS)
            instruction "1. Start Docker Desktop or your Docker runtime."
            command_hint "open -a Docker"
            ;;

        Windows)
            instruction "1. Start Docker Desktop from the Start menu."
            ;;

        "Windows / WSL")
            instruction "1. Start Docker Desktop on Windows."
            command_hint "Verify that WSL integration is enabled."
            ;;

        Linux)
            instruction "1. Start your Docker runtime."
            command_hint "sudo systemctl start docker"
            command_hint "For Docker Desktop, open the application."
            ;;

        *)
            instruction "1. Start your Docker runtime."
            ;;
    esac

    instruction "2. Wait until Docker is ready."
    instruction "3. SonarQube will start automatically."
}

# ============================================================
# Docker validation
# ============================================================

docker_ready() {
    command -v docker >/dev/null 2>&1 &&
        docker info >/dev/null 2>&1 &&
        docker compose version >/dev/null 2>&1 &&
        [ "$(docker info --format '{{.OSType}}' 2>/dev/null)" = "linux" ]
}

wait_for_docker() {
    printf '\n'

    success "No development restart required."

    separator

    printf '%sWaiting for Docker · Retrying every %ss%s\n' \
        "$YELLOW" "$DOCKER_RETRY_INTERVAL" "$RESET"


    until docker_ready; do
        sleep "$DOCKER_RETRY_INTERVAL" &
        wait "$!"
    done

    printf '\n'

    success "Docker is now available."
    info "Resuming code quality initialization..."

    printf '\n'
}

validate_docker() {
    info "Checking Docker availability..."

    if ! command -v docker >/dev/null 2>&1; then
        error "Docker is not installed or is not available in PATH."

        echo "Docker is required to run the local code quality environment."

        docker_install_instructions
        wait_for_docker
        return 0
    fi

    if ! docker info >/dev/null 2>&1; then
        error "Docker is not running or cannot be reached."

        echo "SonarQube requires an active Docker runtime."
        echo "Code quality analysis is temporarily unavailable."

        docker_start_instructions
        wait_for_docker
        return 0
    fi

    if ! docker compose version >/dev/null 2>&1; then
        error "Docker Compose is not available."

        echo "The local code quality environment requires Docker Compose."

        resolution

        case "$OS" in
            Linux)
                instruction "1. Install the Docker Compose plugin."
                command_hint "https://docs.docker.com/compose/install/linux/"
                ;;
            *)
                instruction "1. Install or update Docker Desktop."
                command_hint "https://docs.docker.com/compose/install/"
                ;;
        esac

        instruction "2. SonarQube will start automatically."

        wait_for_docker
        return 0
    fi

    if [ "$(docker info --format '{{.OSType}}' 2>/dev/null)" != "linux" ]; then
        error "Linux containers are required."

        resolution

        instruction "1. Switch Docker to Linux containers."
        instruction "2. SonarQube will start automatically."

        wait_for_docker
        return 0
    fi

    success "Docker runtime is available."
    success "Docker Compose is available."
}

# ============================================================
# Runtime lifecycle management
# ============================================================

sonar_healthy() {
    local container_id
    local health

    container_id=$(docker compose ps -q sonarqube 2>/dev/null) ||
        return 1

    [ -n "$container_id" ] || return 1

    health=$(docker inspect \
        --format '{{if .State.Health}}{{.State.Health.Status}}{{else}}{{.State.Status}}{{end}}' \
        "$container_id" 2>/dev/null) || return 1

    [ "$health" = "healthy" ]
}

recover_services() {
    stop_watcher

    if ! docker_ready; then
        error "Docker runtime became unavailable."

        echo "Code quality services are temporarily paused."

        wait_for_docker
    else
        warning "SonarQube is unavailable or unhealthy."
    fi

    info "Recovering code quality services..."

    SONAR_STARTED=1

    if ! npm run --silent start; then
        error "Unable to recover code quality services."
        warning "Recovery will be retried automatically."
        return 1
    fi

    if ! npm run --silent provision; then
        error "Unable to restore quality profiles."
        return 1
    fi

    success "SonarQube services recovered."
    info "Refreshing code quality analysis..."

    if ! bash ../../scripts/toolchain.sh exec quality \
        npm run --silent analyze; then

        error "Code quality analysis completed with errors."
        warning "Review the analysis logs."
    else
        success "Code quality analysis completed successfully."
    fi

    success "Dashboard: http://localhost:9000"

    start_watcher

    return 0
}

monitor_services() {
    printf '\n'

    info "Monitoring code quality services."
    info "Health check interval: ${HEALTH_CHECK_INTERVAL}s"

    while true; do
        sleep "$HEALTH_CHECK_INTERVAL" &
        wait "$!"

        if ! docker_ready || ! sonar_healthy; then
            until recover_services; do
                sleep "$DOCKER_RETRY_INTERVAL" &
                wait "$!"
            done
        elif [ -z "$WATCHER_PID" ] ||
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
validate_docker

printf '\n'

info "Validating code quality toolchains..."

if ! npm run --silent check:tools; then
    error "Required code quality tools are unavailable."

    resolution

    instruction "Review the toolchain validation output above."
    instruction "Install the missing tools and restart development."

    standby
fi

success "Code quality toolchains validated."

printf '\n'

info "Starting SonarQube and its isolated PostgreSQL database..."

SONAR_STARTED=1

if ! npm run --silent start; then
    error "Unable to start the code quality environment."

    resolution

    instruction "Review the Docker Compose output above."
    instruction "Verify Docker resources and port 9000 availability."
    instruction "Restart the development session."

    standby
fi

success "SonarQube containers are running."

printf '\n'

info "Configuring quality profiles..."

if ! npm run --silent provision; then
    error "Unable to configure SonarQube quality profiles."

    resolution

    instruction "Verify packages/code-quality/.env."
    instruction "Check the project key and authentication tokens."
    instruction "Restart the development session."

    standby
fi

success "Quality profiles configured."

# ============================================================
# Initial analysis
# ============================================================

printf '\n'
separator

printf '%sDashboard:%s http://localhost:9000\n' \
    "$BOLD" "$RESET"

separator
printf '\n'

info "Starting initial code quality analysis..."

if ! bash ../../scripts/toolchain.sh exec quality \
    npm run --silent analyze; then

    error "Code quality analysis completed with errors."

    warning "Review the reports in packages/code-quality/.cache/logs."

else
    success "Code quality analysis completed successfully."
fi

printf '\n'
separator

success "SonarQube dashboard remains available."

printf '%sStatus: Ready%s\n' "$GRAY" "$RESET"

start_watcher
monitor_services
