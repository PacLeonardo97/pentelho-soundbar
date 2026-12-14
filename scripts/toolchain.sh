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
        sonar-scanner) value sonar-scanner-cli ;;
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
    if [ "${1##*/}" = "sonar-scanner" ]; then
        local detected_version

        detected_version=$(printf '%s\n' "$output" |
            sed -nE 's/.*SonarScanner( CLI)?[[:space:]]+([0-9]+\.[0-9]+\.[0-9]+\.[0-9]+)[[:space:]]*$/\2/p' |
            head -1)

        [ -n "$detected_version" ] || return 1

        printf '%s\n' "$detected_version"
        return 0
    fi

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
                sonar-scanner) spec="sonar-scanner-cli@$(required sonar-scanner)" ;;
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
        quality) tools='node npm rustc cargo rustfmt cargo-fmt cargo-clippy python3 cargo-llvm-cov sonar-scanner cppcheck' ;;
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
        trap 'rm -rf "$dispatch"' EXIT
        trap '[ -z "$child" ] || kill -s INT -- "-$child" 2>/dev/null || true' INT
        trap '[ -z "$child" ] || kill -s TERM -- "-$child" 2>/dev/null || true' TERM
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
        # Job control prevents Bash from giving async children an ignored SIGINT.
        # Give interactive children the terminal; keep noninteractive waits interruptible.
        set -m
        "$@" <&0 &
        child=$!
        status=0
        if [ -t 0 ] && [ -t 1 ]; then
            fg %1 >/dev/null || status=$?
            set +m
        else
            set +m
            wait "$child" || status=$?
        fi
        if kill -0 "$child" 2>/dev/null; then wait "$child" || status=$?; fi
        exit "$status"
        ;;
    *) echo 'Usage: toolchain.sh doctor|versions|check GROUP|exec GROUP COMMAND [ARG...]' >&2; exit 2 ;;
esac
