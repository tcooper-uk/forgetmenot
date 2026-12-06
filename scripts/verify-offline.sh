#!/usr/bin/env bash
set -euo pipefail

root="$(cd -- "$(dirname -- "$0")/.." && pwd)"
binary="${1:-$root/target/release/forgetmenot}"
binary="$(cd -- "$(dirname -- "$binary")" && pwd)/$(basename -- "$binary")"
test -x "$binary"

case "$(uname -s):$(uname -m)" in
    Darwin:arm64)
        if [ "$(lipo -archs "$binary")" != arm64 ]; then
            echo 'Expected an arm64 release executable.' >&2
            exit 1
        fi
        otool -L "$binary" | awk '
            { print }
            NR > 1 && $1 !~ /^\/(usr\/lib|System\/Library)\// { extra = 1 }
            END { exit extra }
        ' >&2
        sandbox-exec -p '(version 1) (allow default) (deny network*)' \
            "$(command -v python3)" "$root/scripts/verify.py" "$binary"
        ;;
    Linux:x86_64)
        docker run --rm --network none \
            --mount "type=bind,src=$binary,dst=/input/forgetmenot,readonly" \
            --mount "type=bind,src=$root/scripts,dst=/checks,readonly" \
            python:3.13-slim-trixie sh -ec \
            'ldd /input/forgetmenot >&2; exec python3 /checks/verify.py /input/forgetmenot'
        ;;
    *)
        echo 'Offline verification supports native Linux x86-64 and macOS arm64.' >&2
        exit 1
        ;;
esac
