#!/usr/bin/env bash
# Sets the version everywhere, then prints the commands that release it.
#   scripts/bump-version.sh 0.2.0
set -euo pipefail
version="${1:?usage: $0 <version>}"
cd "$(dirname "$0")/.."
npm version "$version" --no-git-tag-version --allow-same-version >/dev/null
node -e '
  const fs = require("fs"), v = process.argv[1];
  const edit = (f, a, b) => fs.writeFileSync(f, fs.readFileSync(f, "utf8").replace(a, b));
  edit("src-tauri/tauri.conf.json", /"version": ".*"/, `"version": "${v}"`);
  edit("src-tauri/Cargo.toml", /^version = ".*"/m, `version = "${v}"`);
  edit("src-tauri/Cargo.lock", /(name = "agent-switcher"\r?\nversion = ").*"/, `$1${v}"`);
' "$version"
echo "git commit -am \"Release v$version\" && git tag v$version && git push origin HEAD v$version"
