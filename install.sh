#!/bin/bash
# Installs or updates Agent Switcher on macOS.
#   curl -fsSL https://raw.githubusercontent.com/DucnvInwave/Agent-Switcher/main/install.sh | bash
set -euo pipefail

REPO="DucnvInwave/Agent-Switcher"
BUNDLE_ID="dev.agentswitcher.app"
APP="Agent Switcher.app"

fail() { echo "agent-switcher: $*" >&2; exit 1; }

[ "$(uname -s)" = "Darwin" ] || fail "this script is for macOS; for Windows see https://github.com/$REPO/releases"
if [ -d /opt/homebrew/Caskroom/agent-switcher ] || [ -d /usr/local/Caskroom/agent-switcher ]; then
  fail "installed with Homebrew; update with: brew upgrade --cask agent-switcher"
fi

if [ -w /Applications ]; then dest=/Applications; else dest="$HOME/Applications"; fi
mkdir -p "$dest"

echo "==> Looking up the latest release"
json=$(curl -fsSL -H "Accept: application/vnd.github+json" "https://api.github.com/repos/$REPO/releases/latest")
# JavaScript for Automation ships with macOS, so no jq or python is needed.
read -r version url sha256 < <(osascript -l JavaScript -e '
  function run(argv) {
    const release = JSON.parse(argv[0]);
    const asset = release.assets.find((a) => a.name.endsWith("_universal.dmg"));
    if (!asset) return "";
    return [release.tag_name, asset.browser_download_url, (asset.digest || "").replace(/^sha256:/, "")].join(" ");
  }' "$json") || true
[ -n "${url:-}" ] || fail "the latest release has no macOS download"
[ -n "${sha256:-}" ] || fail "the latest release publishes no checksum"

tmp=$(mktemp -d)
mount="$tmp/mnt"
cleanup() {
  hdiutil detach -force -quiet "$mount" 2>/dev/null || true
  rm -rf "$tmp"
}
trap cleanup EXIT

echo "==> Downloading Agent Switcher $version"
curl -fL --progress-bar -o "$tmp/app.dmg" "$url"
[ "$(shasum -a 256 "$tmp/app.dmg" | cut -d' ' -f1)" = "$sha256" ] || fail "the download is corrupt (checksum mismatch)"

echo "==> Installing to $dest/$APP"
mkdir -p "$mount"
hdiutil attach -nobrowse -readonly -noautoopen -quiet -mountpoint "$mount" "$tmp/app.dmg"
running() { [ "$(osascript -e "application id \"$BUNDLE_ID\" is running" 2>/dev/null)" = "true" ]; }
if running; then
  osascript -e "tell application id \"$BUNDLE_ID\" to quit" >/dev/null 2>&1 || true
  for _ in $(seq 20); do running || break; sleep 0.5; done
fi
rm -rf "${dest:?}/$APP"
ditto "$mount/$APP" "$dest/$APP"
# The app is not notarized; without this Gatekeeper refuses to open it.
xattr -dr com.apple.quarantine "$dest/$APP" 2>/dev/null || true
echo "==> Agent Switcher $version is installed"
open "$dest/$APP"
