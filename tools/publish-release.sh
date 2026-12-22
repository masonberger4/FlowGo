#!/usr/bin/env bash
# Publishes an installer as a GitHub release, with the latest.json that the
# app reads (crates/flowgo-update). Run by CI on main:
#   tools/publish-release.sh INSTALLER VERSION
set -euo pipefail

installer=$1
version=$2

# A change to the notes alone is not an update to offer.
last=$(git tag --list 'v*' --sort=-version:refname | head -n 1)
if [ -n "$last" ] && git diff --quiet "$last" HEAD -- . ':!memory' ':!.claude' ':!.github' ':!tools' ':!*.md'; then
  echo "Nothing in the app changed since $last."
  exit 0
fi

manifest=$(mktemp -d)/latest.json
jq -n \
  --arg version "$version" \
  --argjson size "$(stat -c %s "$installer")" \
  --arg sha256 "$(sha256sum "$installer" | cut -d ' ' -f 1)" \
  '{version: $version, size: $size, sha256: $sha256}' > "$manifest"

# gh uploads the files before it makes the release public, so the app never
# finds one without its installer.
commit=$(git rev-parse HEAD)
gh release create "v$version" "$installer" "$manifest" \
  --target "$commit" \
  --title "FlowGo $version" \
  --notes "FlowGo for Windows 11, built from $commit." \
  --latest
