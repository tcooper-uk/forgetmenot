#!/usr/bin/env bash
# Build, check, and publish the release executable for this machine.
#
#   scripts/release.sh 0.1.0                 # build here and upload to the v0.1.0 release
#   scripts/release.sh 0.1.0 --prerelease    # the same, marked as a pre-release
#   scripts/release.sh 0.1.0 --dist-only     # build and package into dist/ only
#
# Run it once on each release machine: an Apple Silicon Mac builds
# aarch64-apple-darwin and a Linux x86-64 machine builds
# x86_64-unknown-linux-gnu. The first run creates a draft GitHub release
# pinned to the current commit. Later runs add their archive to that draft.
# Once every target in TARGETS is attached, the release is published and the
# tag is created.
set -euo pipefail

TARGETS=(aarch64-apple-darwin x86_64-unknown-linux-gnu)

usage() {
    sed -n '2,13p' "$0" | sed 's/^# \{0,1\}//' >&2
    exit 2
}

fail() {
    echo "release: $*" >&2
    exit 1
}

version=""
prerelease=false
dist_only=false
for arg in "$@"; do
    case "$arg" in
        --prerelease) prerelease=true ;;
        --dist-only) dist_only=true ;;
        -h | --help) usage ;;
        -*) fail "unknown option: $arg" ;;
        *) [ -z "$version" ] || usage; version="$arg" ;;
    esac
done
[ -n "$version" ] || usage

root="$(cd -- "$(dirname -- "$0")/.." && pwd)"
cd "$root"

[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.]+)?$ ]] || fail "invalid version: $version"
grep -qx "version = \"$version\"" Cargo.toml || fail "Cargo.toml version is not $version"

case "$(uname -s):$(uname -m)" in
    Darwin:arm64) target=aarch64-apple-darwin ;;
    Linux:x86_64) target=x86_64-unknown-linux-gnu ;;
    *) fail "releases are built on native macOS arm64 or Linux x86-64, not $(uname -s) $(uname -m)" ;;
esac

tag="v$version"
name="fmn-$tag-$target"

if [ "$dist_only" = false ]; then
    command -v gh > /dev/null || fail "the GitHub CLI (gh) is required to publish. Use --dist-only to build without it."
    gh auth status > /dev/null 2>&1 || fail "gh is not logged in. Run: gh auth login"
    [ -z "$(git status --porcelain)" ] || fail "the working tree has uncommitted changes"

    git fetch --quiet origin main
    head="$(git rev-parse HEAD)"

    # A draft release has no tag yet, so find it in the list of releases.
    state="$(gh api 'repos/{owner}/{repo}/releases?per_page=100' \
        --jq ".[] | select(.tag_name == \"$tag\") | \"\\(.draft) \\(.target_commitish)\"")"
    if [ -z "$state" ]; then
        [ "$head" = "$(git rev-parse origin/main)" ] \
            || fail "HEAD is not origin/main. Run: git checkout main && git pull"
        echo "release: creating draft $tag at $head" >&2
        flags=()
        [ "$prerelease" = true ] && flags+=(--prerelease)
        gh release create "$tag" --draft --target "$head" --title "$tag" \
            --generate-notes "${flags[@]+"${flags[@]}"}" > /dev/null
    else
        read -r draft pinned <<< "$state"
        [ "$draft" = true ] || fail "$tag is already published"
        [ "$head" = "$pinned" ] \
            || fail "the draft $tag is pinned to $pinned. Run: git checkout $pinned"
        echo "release: adding $target to draft $tag at $head" >&2
    fi
fi

echo "release: fetching pinned build inputs" >&2
python3 scripts/setup.py
cargo fetch --locked

echo "release: testing" >&2
cargo test --release --locked --offline

echo "release: building" >&2
cargo build --release --locked --offline

echo "release: verifying offline" >&2
scripts/verify-offline.sh

echo "release: packaging $name" >&2
rm -rf "dist/$name" "dist/$name.tar.gz" "dist/$name.tar.gz.sha256"
mkdir -p "dist/$name"
cp target/release/fmn README.md LICENSE-MIT LICENSE-APACHE "dist/$name/"
tar -C dist -czf "dist/$name.tar.gz" "$name"
if command -v sha256sum > /dev/null; then
    (cd dist && sha256sum "$name.tar.gz" > "$name.tar.gz.sha256")
else
    (cd dist && shasum -a 256 "$name.tar.gz" > "$name.tar.gz.sha256")
fi
rm -r "dist/$name"

if [ "$dist_only" = true ]; then
    echo "release: wrote dist/$name.tar.gz" >&2
    exit 0
fi

echo "release: uploading $name" >&2
gh release upload "$tag" "dist/$name.tar.gz" "dist/$name.tar.gz.sha256" --clobber

assets="$(gh release view "$tag" --json assets --jq '.assets[].name')"
missing=()
for t in "${TARGETS[@]}"; do
    grep -qx "fmn-$tag-$t.tar.gz" <<< "$assets" || missing+=("$t")
done

if [ "${#missing[@]}" -gt 0 ]; then
    echo "release: draft $tag still needs: ${missing[*]}" >&2
    echo "release: run scripts/release.sh $version on a machine for each, at commit $(git rev-parse HEAD)" >&2
    exit 0
fi

gh release edit "$tag" --draft=false > /dev/null
echo "release: published $(gh release view "$tag" --json url --jq .url)" >&2
