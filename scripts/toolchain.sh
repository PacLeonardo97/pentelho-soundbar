#!/bin/bash
# Compatible with macOS Bash 3.2 and Linux. Never installs tools implicitly.
set -eu
ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
export MISE_AUTO_INSTALL=0 MISE_EXEC_AUTO_INSTALL=0 RUSTUP_AUTO_INSTALL=0
value() {
    # Deliberately accepts only the literal declarations used in mise.toml.
    sed -n "s/^$1 = .*\"\([0-9][0-9.]*\)\".*/\1/p" "$ROOT/mise.toml" | head -1
}
required() {
    case "$1" in
        node) value node ;;
        npm) value npm_version ;;
        rustc|cargo) value rust ;;
        rustfmt|cargo-fmt) value rustfmt_version ;;
        cargo-clippy) value clippy_version ;;
        cargo-watch) value '"cargo:cargo-watch"' ;;
        cargo-llvm-cov) value '"cargo:cargo-llvm-cov"' ;;
        cppcheck) value cppcheck_version ;;
        python3) value python_min ;;
    esac
}
version() {
    local output
    case "${1##*/}" in
        cargo-llvm-cov)
            output=$("$1" llvm-cov --version 2>/dev/null) ||
                output=$("$1" --version 2>/dev/null) ||
                return 1
            ;;
        *)
            output=$("$1" --version 2>/dev/null) || return 1
            ;;
    esac
    case "$output" in *-nightly*|*-beta*|*-alpha*|*-dev*) return 1 ;; esac
    printf '%s\n' "$output" | sed -n '1s/^[^0-9]*\([0-9][0-9.]*\).*/\1/p'
}
at_least() {
    awk -v actual="$1" -v minimum="$2" 'BEGIN {split(actual,a,"."); split(minimum,b,"."); for(i=1;i<=3;i++){if(a[i]+0>b[i]+0)exit 0;if(a[i]+0<b[i]+0)exit 1}exit 0}'
}
compatible() {
    [ -n "$2" ] || return 1
    if [ "$1" = python3 ]; then at_least "$2" "$(required "$1")"; else [ "$2" = "$(required "$1")" ]; fi
}
resolve() {
    tool=$1
    found=$(command -v "$tool" || true)
    detected=$(version "${found:-/nonexistent}" || true)
    provider=PATH
    # Explicitly installed frontend tools also work in clean preview environments.
    # Keep compatible PATH tools first; never install or relax version checks here.
    if ! compatible "$tool" "$detected"; then
        case "$tool" in
            node|npm)
                for candidate in "$ROOT/apps/web/node_modules/.bin/$tool" "$ROOT/node_modules/.bin/$tool"; do
                    candidate_version=$(version "$candidate" || true)
                    if compatible "$tool" "$candidate_version"; then
                        found=$candidate
                        detected=$candidate_version
                        provider=workspace
                        break
                    fi
                done
                ;;
        esac
    fi
    if ! compatible "$tool" "$detected"; then
        provider=mise
        if ! command -v mise >/dev/null || ! at_least "$(version mise)" "$(value min_version)"; then
            provider=missing
        else
            case "$tool" in
                node|npm) spec="node@$(value node)" ;;
                rustc|cargo|rustfmt|cargo-fmt|cargo-clippy) spec="rust@$(value rust)" ;;
                cargo-watch) spec="cargo:cargo-watch@$(required cargo-watch)" ;;
                cargo-llvm-cov) spec="cargo:cargo-llvm-cov@$(required cargo-llvm-cov)" ;;
                cppcheck) spec="" ;;
                python3) spec="python@$(value python)" ;;
            esac
            if [ -n "$spec" ]; then
                found=$(mise -C "$ROOT" which "$tool" --tool "$spec" 2>/dev/null || true)
            else
                found=""
            fi
            if [ "$tool" = rustc ] || [ "$tool" = cargo ] || [ "$tool" = rustfmt ] || [ "$tool" = cargo-fmt ] || [ "$tool" = cargo-clippy ]; then
                # Mise's Rust backend returns rustup proxies. Resolve the real binary.
                rustup_bin=$(command -v rustup || true)
                if [ -n "$rustup_bin" ]; then
                    found=$("$rustup_bin" which --toolchain "$(value rust)" "$tool" 2>/dev/null || true)
                fi
            fi
            detected=$(version "${found:-/nonexistent}" || true)
        fi
    fi
    if [ "$provider" = missing ] || ! compatible "$tool" "$detected"; then
        printf '%s | required=%s | found=%s | provider=%s | path=%s | INCOMPATIBLE\n' "$tool" "$(required "$tool")" "${detected:-absent}" "$provider" "${found:-absent}" >&2
        echo "Install the required $tool version manually, or run mise install explicitly. See docs/TOOLCHAINS.md." >&2
        return 1
    fi
    printf '%s | required=%s | found=%s | provider=%s | path=%s | OK\n' "$tool" "$(required "$tool")" "$detected" "$provider" "$found" >&2
    selected=$found
}
select_group() {
    case "$1" in
        node) tools='node npm' ;;
        rust) tools='rustc cargo rustfmt cargo-fmt cargo-clippy' ;;
        watch) tools='rustc cargo rustfmt cargo-fmt cargo-clippy cargo-watch' ;;
        python) tools='python3' ;;
        quality) tools='node npm rustc cargo rustfmt cargo-fmt cargo-clippy python3 cargo-llvm-cov cppcheck' ;;
        all) tools='node npm rustc cargo rustfmt cargo-fmt cargo-clippy cargo-watch python3' ;;
        *) echo "Unknown tool group: $1" >&2; return 2 ;;
    esac
}
mode=${1:-doctor}
case "$mode" in
    doctor|versions)
        failed=0
        for item in node npm rustc cargo rustfmt cargo-fmt cargo-clippy cargo-watch python3; do resolve "$item" || failed=1; done
        echo "mise (optional): $(command -v mise || true) $(version mise || true); minimum=$(value min_version)"
        for item in make bash git cc clang cmake pkg-config ffmpeg ffprobe yt-dlp docker espeak-ng piper; do
            executable=$(command -v "$item" || true)
            flag=--version
            case "$item" in ffmpeg|ffprobe) flag=-version ;; esac
            output=$("${executable:-/nonexistent}" "$flag" 2>/dev/null | head -1 || true)
            printf '%s | required=OS/feature package | found=%s | provider=PATH | path=%s | %s (advisory)\n' "$item" "${output:-unknown}" "${executable:-absent}" "$(if [ -n "$executable" ]; then echo AVAILABLE; else echo MISSING; fi)"
        done
        if [ -x "$ROOT/node_modules/.bin/turbo" ]; then
            echo "turbo | required=package-lock.json | found=$("$ROOT/node_modules/.bin/turbo" --version) | provider=local npm | path=$ROOT/node_modules/.bin/turbo | AVAILABLE"
        else
            echo 'turbo | required=package-lock.json | provider=local npm | MISSING: run make setup'
        fi
        exit "$failed"
        ;;
    exec|check)
        shift
        select_group "${1:?tool group required}"
        shift
        dispatch=$(mktemp -d "${TMPDIR:-/tmp}/soundbot-tools.XXXXXXXX")
        child=
        shutdown_timer=
        shutdown_status=0
        pending_signal=
        pending_status=0
        launching=0
        terminal_python=
        terminal_group=
        terminal_state=

        transfer_terminal() {
            "$terminal_python" -c 'import os,signal,sys; signal.signal(signal.SIGTTOU,signal.SIG_IGN); os.tcsetpgrp(0,int(sys.argv[1]))' "$1"
        }

        cleanup_dispatch() {
            trap '' INT TERM HUP

            if [ -n "$terminal_group" ]; then
                transfer_terminal "$terminal_group" 2>/dev/null || true
                stty "$terminal_state" 2>/dev/null || true
            fi

            if [ -n "$shutdown_timer" ]; then
                kill "$shutdown_timer" 2>/dev/null || true
                wait "$shutdown_timer" 2>/dev/null || true
            fi

            rm -rf "$dispatch"
        }

        forward_signal() {
            local signal="$1"
            local status="$2"

            if [ "$shutdown_status" -ne 0 ]; then
                return 0
            fi

            if [ -z "$child" ] && [ "$launching" -eq 1 ]; then
                if [ -z "$pending_signal" ]; then
                    pending_signal=$signal
                    pending_status=$status
                fi
                return 0
            fi

            shutdown_status="$status"

            trap ':' INT TERM HUP

            if [ -z "$child" ]; then
                exit "$status"
            fi

            (
                timer_sleep=

                cancel_timer() {
                    if [ -n "$timer_sleep" ]; then
                        kill -TERM "$timer_sleep" 2>/dev/null || true
                        wait "$timer_sleep" 2>/dev/null || true
                    fi

                    exit 0
                }

                trap 'cancel_timer' TERM
                trap '' INT HUP

                sleep 30 &
                timer_sleep=$!

                wait "$timer_sleep" || exit 0

                kill -s KILL -- "-$child" 2>/dev/null || true
            ) </dev/null >/dev/null 2>&1 &

            shutdown_timer=$!

            kill -s "$signal" -- "-$child" 2>/dev/null || true
            kill -s CONT -- "-$child" 2>/dev/null || true
        }

        trap 'cleanup_dispatch' EXIT
        trap 'forward_signal INT 130' INT
        trap 'forward_signal TERM 143' TERM
        trap 'forward_signal HUP 129' HUP
        for item in $tools; do
            resolve "$item"
            printf '#!/bin/bash\nexec %q "$@"\n' "$selected" > "$dispatch/$item"
            chmod +x "$dispatch/$item"
        done
        if [ "$mode" = check ]; then exit 0; fi
        export PATH="$dispatch:$PATH"
        if [ "$#" -eq 0 ]; then echo 'Missing command after tool group.' >&2; exit 2; fi
        if ! command -v "$1" >/dev/null 2>&1; then
            echo "Command $1 is missing. Run make setup for project dependencies; see docs/TOOLCHAINS.md." >&2
            exit 127
        fi
        if [ -t 0 ] && [ -t 1 ]; then
            # Bash has no tcsetpgrp builtin. Resolve the existing Python only
            # for terminal ownership; noninteractive Node/Rust need no Python.
            resolve python3
            terminal_python=$selected
            terminal_group=$("$terminal_python" -c 'import os; print(os.tcgetpgrp(0))')
            terminal_state=$(stty -g)
        fi
        # Enable job control only to establish a separate child process group
        # and default SIGINT disposition. Disable it BEFORE tcsetpgrp: otherwise
        # Bash steals the terminal back. Unlike fg, wait runs traps immediately.
        launching=1
        set -m
        "$@" <&0 &
        child=$!
        set +m
        status=0
        if [ -n "$terminal_group" ]; then
            if kill -0 "$child" 2>/dev/null; then
                if ! transfer_terminal "$child"; then
                    # A short-lived command can exit before terminal handoff.
                    if kill -0 "$child" 2>/dev/null; then
                        forward_signal TERM 143
                    fi
                fi
            fi
            kill -s CONT -- "-$child" 2>/dev/null || true
        fi
        # A signal can arrive between fork and recording $!: forward it now.
        if [ -n "$pending_signal" ]; then
            forward_signal "$pending_signal" "$pending_status"
        fi
        wait "$child" || status=$?
        while kill -0 "$child" 2>/dev/null; do
            wait "$child" || status=$?
        done

        if [ "$shutdown_status" -ne 0 ]; then
            # Recover the final child status after an interrupted wait.
            status=0
            wait "$child" || status=$?

            shutdown_deadline=$((SECONDS + 33))

            while kill -0 -- "-$child" 2>/dev/null; do
                if [ "$SECONDS" -ge "$shutdown_deadline" ]; then
                    kill -s KILL -- "-$child" 2>/dev/null || true

                    echo "Unable to confirm process group termination." >&2
                    exit 1
                fi

                sleep 0.1
            done

            # Preserve explicit application exit codes.
            # A successful or signal-terminated child retains
            # the conventional supervisor interruption status.
            if [ "$status" -gt 0 ] && [ "$status" -lt 126 ]; then
                exit "$status"
            fi

            exit "$shutdown_status"
        fi

        exit "$status"
        ;;
    *) echo 'Usage: toolchain.sh doctor|versions|check GROUP|exec GROUP COMMAND [ARG...]' >&2; exit 2 ;;
esac
