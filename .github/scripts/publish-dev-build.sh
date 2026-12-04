#!/usr/bin/env bash
set -euo pipefail

tag=dev-build
notes="Latest build of the dev branch, replaced on every push.

Built from ${GITHUB_SHA:0:7}: $(git log -1 --format=%s "$GITHUB_SHA")

- Windows: solar-hub-dev-windows-x64-setup.exe
- Ubuntu: solar-hub-dev-amd64.deb (sudo apt install ./solar-hub-dev-amd64.deb) or solar-hub-dev-amd64.AppImage
- Android (64-bit phones): solar-hub-dev-arm64.apk

Dev builds install as \"Solar Hub Dev\", next to the normal app."

for attempt in 1 2 3; do
  gh release view "$tag" >/dev/null 2>&1 && break
  gh release create "$tag" --prerelease --title "Dev build" --notes "$notes" --target "$GITHUB_SHA" || sleep 5
done

git tag -f "$tag" "$GITHUB_SHA"
git push -f origin "refs/tags/$tag" || true
gh release edit "$tag" --prerelease --title "Dev build" --notes "$notes"
gh release upload "$tag" "$@" --clobber
